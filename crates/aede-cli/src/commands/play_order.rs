//! Local path occurrences use the core queue, including repeated playlist entries.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

use aede_core::playback::shuffle::SmartShuffle;
use aede_core::playback::{Queue, Repeat};

use super::*;
use crate::args::{PlaybackOptions, PlaybackShuffle};

#[derive(Debug)]
pub(super) struct PlaybackCheckpoint {
    queue: Queue,
    mode: PlaybackShuffle,
    revision: u64,
    seed: u64,
    mode_seed: u64,
}

pub(super) struct PlaybackOrder {
    queue: Queue,
    selections: Vec<Option<aede_core::sacd::Selection>>,
    image_members: Vec<Option<String>>,
    mode: PlaybackShuffle,
    revision: u64,
    seed: u64,
    mode_seed: u64,
    smart: Option<SmartShuffle>,
    preparing_advance: bool,
    last_active: Option<usize>,
    checkpoint: Option<Arc<PlaybackCheckpoint>>,
}

impl PlaybackOrder {
    #[cfg(test)]
    pub(super) fn new(
        paths: &[PathBuf],
        catalog: Option<&Catalog>,
        options: &PlaybackOptions,
    ) -> Result<Self, Box<dyn Error>> {
        Self::new_selected(paths, &vec![None; paths.len()], catalog, options)
    }

    #[cfg(test)]
    pub(super) fn new_selected(
        paths: &[PathBuf],
        selections: &[Option<aede_core::sacd::Selection>],
        catalog: Option<&Catalog>,
        options: &PlaybackOptions,
    ) -> Result<Self, Box<dyn Error>> {
        Self::new_sources(
            paths,
            selections,
            &vec![None; paths.len()],
            catalog,
            options,
        )
    }

    pub(super) fn new_sources(
        paths: &[PathBuf],
        selections: &[Option<aede_core::sacd::Selection>],
        members: &[Option<aede_core::data_image::Entry>],
        catalog: Option<&Catalog>,
        options: &PlaybackOptions,
    ) -> Result<Self, Box<dyn Error>> {
        if paths.len() != selections.len() || paths.len() != members.len() {
            return Err("invalid playback source selections".into());
        }
        // These IDs identify occurrences in this path selection, rather than
        // looking up catalog IDs: direct files need no catalog and M3U repeats
        // must remain distinct. Smart metadata uses separate real catalog IDs.
        let entries = (0..paths.len())
            .map(|index| Id::try_from(index).map_err(|_| "too many playback entries"))
            .collect::<Result<Vec<_>, _>>()?;
        let seed = options.seed.unwrap_or_else(fresh_seed);
        let mut order = Self {
            queue: Queue::new(entries, None),
            selections: selections.to_vec(),
            image_members: members
                .iter()
                .map(|m| m.as_ref().map(|e| e.path.clone()))
                .collect(),
            mode: PlaybackShuffle::Off,
            revision: 0,
            seed,
            mode_seed: seed,
            smart: None,
            preparing_advance: false,
            last_active: None,
            checkpoint: None,
        };
        order.queue.set_repeat(options.repeat);
        order.change_mode(options.shuffle, catalog, paths)?;
        order.queue.play();
        Ok(order)
    }

    pub(super) fn current(&self) -> Option<usize> {
        self.queue.current_entry()
    }

    pub(super) fn checkpoint(&mut self) -> Arc<PlaybackCheckpoint> {
        if let Some(checkpoint) = &self.checkpoint {
            return Arc::clone(checkpoint);
        }
        // Cursor/position vary per visit; the playing permutation and its
        // neighbouring cycles are shared until an order or cycle changes.
        let checkpoint = Arc::new(PlaybackCheckpoint {
            queue: self.queue.clone(),
            mode: self.mode,
            revision: self.revision,
            seed: self.seed,
            mode_seed: self.mode_seed,
        });
        self.checkpoint = Some(Arc::clone(&checkpoint));
        checkpoint
    }

    pub(super) fn restore_checkpoint(
        &mut self,
        checkpoint: &PlaybackCheckpoint,
        index: usize,
        catalog: Option<&Catalog>,
        paths: &[PathBuf],
    ) -> Res {
        let mut queue = checkpoint.queue.clone();
        if !queue.select_entry(index) {
            return Err("playback occurrence is missing from its heard order".into());
        }
        let repeat = self.queue.repeat();
        let mode = self.mode;
        let revision = self.revision;
        let mode_seed = self.mode_seed;
        self.queue = queue;
        self.queue.set_repeat(repeat);
        self.preparing_advance = false;
        self.last_active = Some(index);
        self.checkpoint = None;
        if revision == checkpoint.revision {
            self.mode = checkpoint.mode;
            self.seed = checkpoint.seed;
            self.mode_seed = checkpoint.mode_seed;
        } else {
            // A newer user toggle belongs to the audible prefix, with the seed
            // chosen for that toggle rather than a later speculative cycle.
            self.seed = mode_seed;
            self.change_mode(mode, catalog, paths)?;
        }
        Ok(())
    }

    pub(super) fn sync_for_command(
        &mut self,
        clock: &PlaybackClock,
        catalog: Option<&Catalog>,
        paths: &[PathBuf],
        active: usize,
        target: Option<&timeline::CommandTarget>,
    ) -> Res {
        if target.is_none() {
            // Before the timeline has a target, restore the active cycle
            // before a shuffle change can discard the saved previous cycle.
            self.focus(active)?;
        }
        self.sync(clock, catalog, paths)?;
        if let Some(target) = target {
            self.restore_checkpoint(&target.checkpoint, target.index, catalog, paths)?;
        }
        Ok(())
    }

    pub(super) fn focus(&mut self, index: usize) -> Res {
        // A natural advance selects the next source before it is opened. Undo
        // that speculative step in its actual cycle, rather than finding the
        // old occurrence at an unrelated position in a new shuffle cycle.
        if self.preparing_advance {
            self.queue.set_position_ms(0);
            self.queue.previous();
            self.preparing_advance = false;
            self.checkpoint = None;
            if self.current() != Some(index) {
                return Err("active playback cycle could not be restored".into());
            }
            if let Some(seed) = self.queue.seed() {
                self.seed = seed;
            }
            return Ok(());
        }
        if !self.queue.select_entry(index) {
            return Err("playback occurrence is missing".into());
        }
        Ok(())
    }

    pub(super) fn activated(&mut self) {
        self.preparing_advance = false;
    }

    pub(super) fn describe_transition(&mut self, labels: &[String]) {
        let Some(next) = self.current() else {
            return;
        };
        if self.mode == PlaybackShuffle::Smart
            && let Some(previous) = self.last_active.filter(|&previous| previous != next)
            && let Some(smart) = &self.smart
        {
            let distance = smart.transition_distance(previous, next);
            if distance
                .is_none_or(|distance| distance > aede_core::playback::shuffle::MAX_STYLE_STEP)
            {
                let reason = distance.map_or_else(
                    || "genre evidence unavailable".to_owned(),
                    |distance| format!("style distance {distance}/1000"),
                );
                eprintln!(
                    "Smart transition: {} → {} ({reason})",
                    labels[previous], labels[next]
                );
            }
        }
        self.last_active = Some(next);
    }

    pub(super) fn continues(&self) -> bool {
        self.queue.repeat() != Repeat::Off
            || self
                .queue
                .cursor()
                .is_some_and(|cursor| cursor + 1 < self.queue.selection().len())
    }

    pub(super) fn repeats(&self) -> bool {
        self.queue.repeat() != Repeat::Off
    }

    pub(super) fn sync(
        &mut self,
        clock: &PlaybackClock,
        catalog: Option<&Catalog>,
        paths: &[PathBuf],
    ) -> Res {
        self.queue.set_repeat(clock.repeat);
        if self.revision != clock.shuffle_revision {
            self.change_mode(clock.shuffle, catalog, paths)?;
            self.revision = clock.shuffle_revision;
        }
        Ok(())
    }

    fn change_mode(
        &mut self,
        mode: PlaybackShuffle,
        catalog: Option<&Catalog>,
        paths: &[PathBuf],
    ) -> Res {
        let order = match mode {
            PlaybackShuffle::Off => (0..paths.len()).collect(),
            PlaybackShuffle::Random => Queue::new(self.queue.selection().to_vec(), Some(self.seed))
                .order()
                .to_vec(),
            PlaybackShuffle::Smart => {
                if self.smart.is_none() {
                    let catalog = catalog
                        .ok_or("smart shuffle needs a catalog; scan the music folder first")?;
                    let ids = catalog
                        .tracks
                        .iter()
                        .filter_map(|track| {
                            Some((
                                (
                                    catalog.file(track.file_id)?.path.as_str(),
                                    track.sacd,
                                    track.image_member.as_deref(),
                                ),
                                track.id,
                            ))
                        })
                        .collect::<BTreeMap<_, _>>();
                    let selected = paths
                        .iter()
                        .enumerate()
                        .map(|(index, path)| {
                            ids.get(&(
                                path.to_string_lossy().as_ref(),
                                self.selections[index],
                                self.image_members[index].as_deref(),
                            ))
                            .copied()
                        })
                        .collect::<Vec<_>>();
                    self.smart = Some(SmartShuffle::from_catalog(catalog, &selected));
                }
                let smart = self
                    .smart
                    .as_ref()
                    .ok_or("smart shuffle metadata is missing")?;
                let prefix = self.queue.cursor().map_or(0, |cursor| cursor + 1);
                let remaining = &self.queue.order()[prefix..];
                let plan = smart.plan_remaining(self.seed, remaining, self.current())?;
                report_smart(&plan.report);
                let mut full = self.queue.order()[..prefix].to_vec();
                full.extend(plan.order);
                full
            }
        };
        let seed = (mode != PlaybackShuffle::Off).then_some(self.seed);
        self.queue.reorder(order, seed)?;
        self.mode = mode;
        self.mode_seed = self.seed;
        self.checkpoint = None;
        if let Some(seed) = seed {
            println!("Shuffle seed: {seed}");
        }
        Ok(())
    }

    pub(super) fn advance(
        &mut self,
        end: PlaybackEnd,
        position_ms: u64,
    ) -> Result<Option<usize>, Box<dyn Error>> {
        self.queue.set_position_ms(position_ms);
        let wraps = matches!(end, PlaybackEnd::Natural | PlaybackEnd::Next)
            && self.queue.repeat() == Repeat::All
            && self
                .queue
                .cursor()
                .is_some_and(|cursor| cursor + 1 == self.queue.selection().len());
        let previous_cycle =
            end == PlaybackEnd::Previous && position_ms <= 3_000 && self.queue.cursor() == Some(0);
        if wraps && self.mode == PlaybackShuffle::Smart {
            let seed = self
                .queue
                .next_seed()
                .ok_or("smart shuffle seed is missing")?;
            let plan = self
                .smart
                .as_ref()
                .ok_or("smart shuffle metadata is missing")?
                .plan(seed, None, self.current());
            if self.queue.set_next_order(plan.order, Some(seed))? {
                report_smart(&plan.report);
            }
        }
        match end {
            PlaybackEnd::Natural => {
                self.queue.finished();
            }
            PlaybackEnd::Next => {
                self.queue.skip_next();
            }
            PlaybackEnd::Previous => {
                self.queue.previous();
            }
            PlaybackEnd::Stop => {
                self.queue.stop();
                self.checkpoint = None;
                return Ok(None);
            }
            PlaybackEnd::SeekRelative(_) => {}
        }
        self.preparing_advance = end == PlaybackEnd::Natural
            && self.queue.repeat() != Repeat::One
            && self.current().is_some();
        if let Some(seed) = self.queue.seed() {
            self.seed = seed;
        }
        if wraps || previous_cycle {
            self.checkpoint = None;
        }
        Ok(self.current())
    }
}

fn report_smart(report: &aede_core::playback::shuffle::SmartShuffleReport) {
    if report.style_breaks > 0
        || report.unknown_transitions > 0
        || report.unknown_tracks > 0
        || report.limited_tracks > 0
        || report.omitted_genres > 0
    {
        eprintln!(
            "Smart shuffle: {} style breaks, {} transitions without genre evidence, {} tracks without genres, {} tracks with limited metadata, {} omitted genres; every selection entry is retained",
            report.style_breaks,
            report.unknown_transitions,
            report.unknown_tracks,
            report.limited_tracks,
            report.omitted_genres,
        );
    }
}

fn fresh_seed() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    (elapsed.as_nanos() as u64) ^ u64::from(std::process::id()).rotate_left(32)
}

#[cfg(test)]
#[path = "play_order_tests.rs"]
mod tests;
