//! Command-line argument parsing.
//!
//! Deliberately minimal, and dependency-free: `--option=value`,
//! `--option value`, `--flag`, and everything else positional. `--` stops
//! option parsing, for paths that begin with a dash.

use std::collections::BTreeMap;

use aede_core::playback::Repeat;
use aede_core::playback::normalization::Mode as NormalizationMode;
use aede_dsp::ToneControls;

/// Requested processing contract for local playback.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum PlaybackPolicy {
    /// Prefer unchanged playback while reporting required output adaptations.
    #[default]
    WithoutEffects,
    /// Refuse any route that cannot preserve the initial integer PCM profile.
    BitPerfect,
    /// Apply selected loudness normalization and tone controls.
    Dsp,
}

impl PlaybackPolicy {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::WithoutEffects => "without-effects",
            Self::BitPerfect => "bit-perfect",
            Self::Dsp => "dsp",
        }
    }
}

/// Explicit DSD transport; ordinary playback continues to decode DSD to PCM.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum DsdOutput {
    #[default]
    Pcm,
    Dop,
}

/// The requested order for a local playback selection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum PlaybackShuffle {
    /// Preserve the selection's original order.
    #[default]
    Off,
    /// Use a seeded uniform permutation.
    Random,
    /// Use the catalog's seeded similarity order.
    Smart,
}

/// Validated transport settings for `aede play`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaybackOptions {
    /// Display local lyrics following the output timeline.
    pub(crate) lyrics: bool,
    /// Initial position within the first played track, in milliseconds.
    pub(crate) seek_ms: u64,
    /// What happens when a track or selection ends naturally.
    pub(crate) repeat: Repeat,
    /// How the selection is ordered.
    pub(crate) shuffle: PlaybackShuffle,
    /// An explicit reproducible seed, permitted only with an enabled shuffle.
    pub(crate) seed: Option<u64>,
}

/// Where a listing starts and how many rows it shows.
///
/// `limit` is `usize::MAX` when `--all` was given: "everything" is a very large
/// window rather than a special case every caller would have to remember.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// Rows skipped before the first one shown.
    pub offset: usize,
    /// Rows shown from there.
    pub limit: usize,
}

impl Window {
    /// Row numbers shown, counting from one, given how many there are in all.
    ///
    /// `None` when the window falls past the end — which is not an error but
    /// does need saying, or an empty screen reads as an empty library.
    pub fn shown(&self, total: usize) -> Option<(usize, usize)> {
        if self.offset >= total {
            return None;
        }
        let last = total.min(self.offset.saturating_add(self.limit));
        Some((self.offset + 1, last))
    }
}

#[derive(Debug, Default, Clone)]
pub struct Args {
    /// First positional value: the command.
    pub command: String,
    pub positionals: Vec<String>,
    flags: BTreeMap<String, Option<String>>,
    /// How each option was written, so an error can quote it back.
    spellings: BTreeMap<String, String>,
}

/// Options whose value is a single token: a number, a path, a keyword.
///
/// Exactly one word is taken, and anything after it goes on being parsed
/// normally — `--limit 10 coltrane` limits to ten and searches for Coltrane.
const VALUED_WORD: &[&str] = &[
    "data",
    "port",
    "bind",
    "protocol",
    "device",
    "device-volume",
    "device-certificate",
    "tls-cert",
    "tls-key",
    "authority",
    "limit",
    "sort",
    "severity",
    "year",
    "output",
    "threads",
    "json-layout",
    "separator",
    "source",
    "offset",
    "stars",
    "file",
    "import",
    "extras",
    "exclude",
    "compress",
    "quality",
    "lang",
    "size",
    "accept",
    "reject",
    "undo",
    "artist-id",
    "artist-ref",
    "credit-ref",
    "lyrics-choice",
    "lyrics-track",
    "normalize",
    "dsp-profile",
    "spectrum-settings",
    "playlist-scope",
    "dsp-preset",
    "playback",
    "output-device",
    "dsd-output",
    "ramp-ms",
    "dsd-pcm-rate",
    "bass",
    "treble",
    "seek",
    "repeat",
    "shuffle",
    "seed",
    "relink",
    "to",
    "undo-relink",
];

/// Options whose value is the **name of something**, and names have spaces in
/// them.
///
/// These take every word up to the next option, exactly as a title typed
/// without quotes is joined into one. `--with Jeff Beck` is the guitarist, not
/// the word "Jeff" followed by a stray "Beck" — and that stray word used to be
/// swallowed into the artist being asked about, which turned
/// `artist Ozzy --with Jeff Beck` into a search for "Ozzy Beck". Silently
/// building a name nobody typed is the worst of the three possible behaviours;
/// the other two are demanding quotes, and this.
///
/// The value still ends at the next `-`, so `--with Jeff Beck --json` works.
/// Putting such an option *before* the positional it competes with — `track
/// --artist Miles Davis So What` — makes it swallow the title too, and the
/// command then says it was given no title rather than answering the wrong
/// question.
const VALUED_NAME: &[&str] = &[
    "artist",
    "instrument",
    "album",
    "with",
    "genre",
    "label",
    "comment",
    "role",
    // "united kingdom", "united states", "new zealand": a country is a name
    // like any other, and demanding quotes for half of them is exactly what
    // this list exists to avoid.
    "country",
    "text",
    "from",
    "tag",
    "query",
    "collection",
];

/// Short spellings, each standing for exactly one long option.
///
/// Deliberately few. A one-letter alias saves four keystrokes and costs a line
/// of documentation for ever, so it is worth it only where the option is typed
/// constantly.
const SHORT: &[(&str, &str)] = &[
    ("h", "help"),
    ("v", "version"),
    ("V", "version"),
    ("j", "json"),
    ("o", "output"),
];

/// Long name behind a short one; an unknown letter keeps its own spelling, and
/// [`Args::as_typed`] is what puts the dashes back on for a message.
fn long_name(short: &str) -> String {
    SHORT
        .iter()
        .find(|(letter, _)| *letter == short)
        .map(|(_, long)| (*long).to_string())
        .unwrap_or_else(|| short.to_string())
}

/// `true` when a word can be the value of the option before it.
///
/// A leading dash means an option, with one exception every command-line tool
/// shares: a lone `-` is the name of standard input, and `--file -` is how a
/// note gets piped in. Refusing it there would refuse the one spelling everyone
/// already knows.
fn is_value(word: &str) -> bool {
    word == "-" || !word.starts_with('-')
}

/// Splits `name=value` into its two halves; `value` is `None` without a `=`.
fn split_option(text: &str) -> (String, Option<String>) {
    match text.split_once('=') {
        Some((name, value)) => (name.to_string(), Some(value.to_string())),
        None => (text.to_string(), None),
    }
}

impl Args {
    pub fn parse(raw: impl IntoIterator<Item = String>) -> Args {
        let mut args = Args::default();
        let mut iter = raw.into_iter().peekable();
        let mut only_positionals = false;

        while let Some(item) = iter.next() {
            if only_positionals {
                args.positionals.push(item);
                continue;
            }
            if item == "--" {
                only_positionals = true;
                continue;
            }
            // A short option is resolved to its long name and then treated
            // exactly like it: `-o file`, `-o=file` and `--output file` are one
            // option written three ways, and only the spelling differs.
            let named = if let Some(rest) = item.strip_prefix("--") {
                let (name, value) = split_option(rest);
                args.spellings.insert(name.clone(), format!("--{name}"));
                Some((name, value))
            } else if item.len() >= 2
                && item.starts_with('-')
                && (item.len() == 2 || item.as_bytes().get(2) == Some(&b'='))
            {
                let (short, value) = split_option(&item[1..]);
                let name = long_name(&short);
                args.spellings.insert(name.clone(), format!("-{short}"));
                Some((name, value))
            } else {
                None
            };
            let Some((name, inline)) = named else {
                args.positionals.push(item);
                continue;
            };

            let value = match inline {
                Some(value) => Some(value),
                None if VALUED_NAME.contains(&name.as_str()) => {
                    let mut words: Vec<String> = Vec::new();
                    while let Some(word) = iter.next_if(|next| is_value(next)) {
                        words.push(word);
                    }
                    (!words.is_empty()).then(|| words.join(" "))
                }
                None if VALUED_WORD.contains(&name.as_str()) => iter.next_if(|next| {
                    is_value(next)
                        || ((name == "bass" || name == "treble") && next.parse::<f32>().is_ok())
                }),
                None => None,
            };
            args.flags.insert(name, value);
        }

        if !args.positionals.is_empty() {
            args.command = args.positionals.remove(0);
        }
        args
    }

    pub fn from_env() -> Args {
        Args::parse(std::env::args().skip(1))
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    /// Options typed, minus those listed, each in the spelling it was typed in.
    ///
    /// What separates "run with nothing", which asks for the help, from "run
    /// with options and no command", which asks for something the program
    /// cannot do and has to be told so. The exceptions are the options that
    /// shape what is printed rather than what is answered: they have the help
    /// itself to act on.
    pub fn options_given_except(&self, ignored: &[&str]) -> Vec<&str> {
        self.flags
            .keys()
            .filter(|k| !ignored.contains(&k.as_str()))
            .map(|k| self.as_typed(k))
            .collect()
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags.get(name).and_then(|v| v.as_deref())
    }

    pub(crate) fn playback_value(&self, name: &str) -> Result<Option<&str>, String> {
        match self.flags.get(name) {
            None => Ok(None),
            Some(Some(value)) if !value.is_empty() => Ok(Some(value)),
            Some(_) => Err(format!("--{name} expects a nonempty value")),
        }
    }

    /// Native DSD-to-PCM clock, independent of final device resampling.
    pub(crate) fn dsd_pcm_rate(&self) -> Result<aede_audio::dsd::ListeningRate, String> {
        let Some(raw) = self.playback_value("dsd-pcm-rate")? else {
            return Ok(Default::default());
        };
        if self.value("dsd-output") == Some("dop") || self.value("playback") == Some("bit-perfect")
        {
            return Err("--dsd-pcm-rate requires PCM listening or export".into());
        }
        let rate = raw
            .parse::<u32>()
            .map_err(|_| "--dsd-pcm-rate expects 88200, 176400 or 352800")?;
        aede_audio::dsd::ListeningRate::from_hz(rate).map_err(|e| e.to_string())
    }
    /// PCM interruption smoothing; explicit configuration requires native output.
    pub(crate) fn ramp_ms(&self) -> Result<Option<u32>, String> {
        let Some(value) = self.playback_value("ramp-ms")? else {
            return Ok(None);
        };
        let value = value
            .parse::<u32>()
            .ok()
            .filter(|ms| *ms <= 100)
            .ok_or("--ramp-ms requires an integer from 0 to 100")?;
        if self.value("dsd-output") == Some("dop") || self.value("playback") == Some("bit-perfect")
        {
            return Err("--ramp-ms is unavailable with DoP or strict bit-perfect output".into());
        }
        Ok(Some(value))
    }
    /// Opt into native Apple ALAC order only for missing multichannel layouts.
    pub(crate) fn assume_alac_layout(&self) -> Result<bool, String> {
        if self.has("assume-alac-layout") && self.value("assume-alac-layout").is_some() {
            return Err("--assume-alac-layout does not accept a value".into());
        }
        let enabled = self.has("assume-alac-layout");
        if enabled
            && (self.value("dsd-output") == Some("dop")
                || self.value("playback") == Some("bit-perfect"))
        {
            return Err(
                "--assume-alac-layout applies to PCM listening, not DoP or strict integer output"
                    .into(),
            );
        }
        Ok(enabled)
    }
    /// Resolve the policy once; explicit effects retain the previous CLI intent.
    pub(crate) fn playback_policy(&self) -> Result<PlaybackPolicy, String> {
        let requested = match self.playback_value("playback")? {
            None => None,
            Some("without-effects") => Some(PlaybackPolicy::WithoutEffects),
            Some("bit-perfect") => Some(PlaybackPolicy::BitPerfect),
            Some("dsp") => Some(PlaybackPolicy::Dsp),
            _ => return Err("--playback expects without-effects, bit-perfect or dsp".into()),
        };
        let normalization = self.playback_normalization()?;
        let tone = self.playback_tone()?;
        let from_file = self.playback_value("dsp-profile")?.is_some();
        let from_library = self.playback_value("dsp-preset")?.is_some();
        if from_file && from_library {
            return Err("Choose --dsp-profile or --dsp-preset".into());
        }
        let profile = from_file || from_library;
        if profile
            && ["normalize", "bass", "treble"]
                .iter()
                .any(|name| self.has(name))
        {
            return Err(format!(
                "{} cannot be combined with --normalize, --bass or --treble",
                if from_file {
                    "--dsp-profile"
                } else {
                    "--dsp-preset"
                }
            ));
        }
        let effects = profile
            || normalization.is_some_and(|mode| mode != NormalizationMode::Off)
            || !tone.is_flat();
        let policy = requested.unwrap_or(if effects {
            PlaybackPolicy::Dsp
        } else {
            PlaybackPolicy::WithoutEffects
        });
        if policy != PlaybackPolicy::Dsp && effects {
            return Err(format!(
                "--playback={} requires --normalize=off and flat bass/treble; select --playback=dsp to apply effects",
                policy.as_str(),
            ));
        }
        let device = self.playback_device()?;
        if policy == PlaybackPolicy::BitPerfect && device.is_none() {
            return Err("--playback=bit-perfect requires an explicit --output-device; use aede play --list-devices".into());
        }
        Ok(policy)
    }

    /// DoP is an explicit compatible-DAC request and cannot honour PCM effects,
    /// the existing strict PCM policy, or a PCM-based terminal visualization.
    pub(crate) fn dsd_output(&self) -> Result<DsdOutput, String> {
        let mode = match self.playback_value("dsd-output")? {
            None | Some("pcm") => DsdOutput::Pcm,
            Some("dop") => DsdOutput::Dop,
            _ => return Err("--dsd-output expects pcm or dop".into()),
        };
        if mode == DsdOutput::Dop {
            if self.playback_policy()? != PlaybackPolicy::WithoutEffects {
                return Err("DoP requires --playback=without-effects; DSP and the strict PCM policy do not apply".into());
            }
            if !self.playback_device()?.is_some_and(|id| {
                ["coreaudio:", "wasapi:", "alsa:hw:"]
                    .iter()
                    .any(|prefix| id.starts_with(prefix) && id.len() > prefix.len())
            }) {
                return Err("DoP requires an explicit coreaudio:<UID>, wasapi:<endpoint-ID> or alsa:hw:<card>,<device> compatible DAC".into());
            }
            if self.has("lyrics") {
                return Err("--lyrics is unavailable with DoP output".into());
            }
        }
        Ok(mode)
    }

    /// Explicit normalization, before the selected policy supplies its default.
    pub(crate) fn playback_normalization(&self) -> Result<Option<NormalizationMode>, String> {
        match self.playback_value("normalize")? {
            None => Ok(None),
            Some("off") => Ok(Some(NormalizationMode::Off)),
            Some("track") => Ok(Some(NormalizationMode::Track)),
            Some("album") => Ok(Some(NormalizationMode::Album)),
            _ => Err("normalization must be off, track or album".into()),
        }
    }

    /// Validate tone values with the same domain rules used by processing.
    pub(crate) fn playback_tone(&self) -> Result<ToneControls, String> {
        let level = |name| -> Result<f64, String> {
            self.playback_value(name)?
                .map(|raw| {
                    raw.parse::<f64>()
                        .map_err(|_| format!("--{name} needs a numeric dB value"))
                })
                .transpose()
                .map(|level| level.unwrap_or(0.0))
        };
        ToneControls::new(level("bass")?, level("treble")?).map_err(|error| error.to_string())
    }

    /// Keep the host-qualified ID literal; the selected backend resolves it.
    pub(crate) fn playback_device(&self) -> Result<Option<&str>, String> {
        let Some(raw) = self.playback_value("output-device")? else {
            return Ok(None);
        };
        let valid = raw.split_once(':').is_some_and(|(host, device)| {
            !host.is_empty()
                && host
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric())
                && !device.is_empty()
                && raw.trim() == raw
                && !raw.chars().any(char::is_control)
        });
        if !valid {
            return Err("--output-device expects a host-qualified device ID, such as alsa:hw:CARD=0,DEV=0; use aede play --list-devices".into());
        }
        Ok(Some(raw))
    }

    /// Local device discovery never starts playback or ignores playback options.
    pub(crate) fn lists_playback_devices(&self) -> Result<bool, String> {
        if !self.has("list-devices") {
            return Ok(false);
        }
        if self.value("list-devices").is_some() {
            return Err("--list-devices does not accept a value".into());
        }
        if !self.positionals.is_empty() {
            return Err("play --list-devices does not accept a music selection".into());
        }
        for name in [
            "playback",
            "output-device",
            "dsd-output",
            "assume-alac-layout",
            "ramp-ms",
            "dsd-pcm-rate",
            "normalize",
            "dsp-profile",
            "dsp-preset",
            "bass",
            "treble",
            "seek",
            "repeat",
            "shuffle",
            "seed",
            "lyrics",
        ] {
            if self.has(name) {
                return Err(format!("--{name} does not apply to play --list-devices"));
            }
        }
        Ok(true)
    }

    /// Parse local transport options without silently ignoring invalid input.
    ///
    /// Seek positions accept seconds, `mm:ss` or `hh:mm:ss`, with up to three
    /// decimal places on seconds. Checked integer arithmetic preserves exact
    /// milliseconds and refuses values outside the transport's `u64` range.
    pub(crate) fn playback_options(&self) -> Result<PlaybackOptions, String> {
        if self.value("lyrics").is_some() {
            return Err("--lyrics does not accept a value".into());
        }
        let value = |name: &str| match self.flags.get(name) {
            None => Ok(None),
            Some(Some(value)) => Ok(Some(value.as_str())),
            Some(None) => Err(format!("--{name} expects a value")),
        };
        let seek_ms = match value("seek")? {
            None => 0,
            Some(raw) => seek_milliseconds(raw).ok_or(
                "--seek expects non-negative seconds, mm:ss or hh:mm:ss (up to three decimal places)",
            )?,
        };
        let repeat = match value("repeat")? {
            None | Some("off") => Repeat::Off,
            Some("one") => Repeat::One,
            Some("all") => Repeat::All,
            _ => return Err("--repeat expects off, one or all".into()),
        };
        let shuffle = match value("shuffle")? {
            None | Some("off") => PlaybackShuffle::Off,
            Some("random") => PlaybackShuffle::Random,
            Some("smart") => PlaybackShuffle::Smart,
            _ => return Err("--shuffle expects off, random or smart".into()),
        };
        let seed = value("seed")?
            .map(|raw| {
                unsigned_decimal(raw).ok_or("--seed expects a whole number from 0 to u64::MAX")
            })
            .transpose()?;
        if seed.is_some() && shuffle == PlaybackShuffle::Off {
            return Err("--seed requires --shuffle=random or --shuffle=smart".into());
        }
        Ok(PlaybackOptions {
            lyrics: self.has("lyrics"),
            seek_ms,
            repeat,
            shuffle,
            seed,
        })
    }

    /// The slice of a result to show: where to start, and how much.
    ///
    /// One reading for the whole program, because paging is only meaningful if
    /// every command agrees on what a window is — and because the interface at
    /// M2 will ask for pages, not for "the first fifty of everything". The
    /// order is already deterministic on every listing, which is what makes a
    /// second page mean anything at all.
    ///
    /// Strict, unlike the old `--limit` reading: `--limit abc` used to fall
    /// back on the default and answer a question nobody asked.
    pub fn window(&self, default_limit: usize) -> Result<Window, String> {
        let offset = self.whole_number("offset")?.unwrap_or(0);
        if self.has("all") && self.value("limit").is_some() {
            return Err("--all and --limit ask for opposite things".into());
        }
        if self.has("all") {
            return Ok(Window {
                offset,
                limit: usize::MAX,
            });
        }
        let limit = match self.whole_number("limit")? {
            // Zero shows nothing, which nobody ever means; "everything" has a
            // name of its own rather than an encoding to remember.
            Some(0) => return Err("--limit=0 would show nothing; --all shows everything".into()),
            Some(n) => n,
            None => default_limit,
        };
        Ok(Window { offset, limit })
    }

    /// A whole number given to an option, refusing anything else.
    pub fn whole_number(&self, name: &str) -> Result<Option<usize>, String> {
        match self.value(name) {
            None => Ok(None),
            Some(raw) => raw
                .parse::<usize>()
                .map(Some)
                .map_err(|_| format!("--{name} expects a whole number, not \"{raw}\"")),
        }
    }

    /// A whole number, or the default when the option was not given.
    ///
    /// Strict, like [`Args::window`]: `--threads abc` used to fall back on the
    /// default and read on however many threads it liked, which is a different
    /// answer to the question rather than a refusal to answer it.
    pub fn number_or(&self, name: &str, default: usize) -> Result<usize, String> {
        Ok(self.whole_number(name)?.unwrap_or(default))
    }

    /// Options that expect a value and were given none.
    ///
    /// `--album` on its own does not narrow anything, so the command would
    /// answer as if no filter had been asked for — the one case where being
    /// quiet gives a wrong answer rather than an incomplete one.
    /// A source needs a provider/tool name; other empty values may clear fields.
    pub fn options_missing_a_value(&self) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(name, value)| {
                value.is_none()
                    && (VALUED_WORD.contains(&name.as_str())
                        || VALUED_NAME.contains(&name.as_str()))
                    || (name.as_str() == "source"
                        && value
                            .as_deref()
                            .is_some_and(|value| value.trim().is_empty()))
            })
            .map(|(name, _)| name.as_str())
            .collect()
    }

    /// Valueless flags cannot interpret an inline value such as `--yes=false`.
    /// Refuse it before presence alone could authorize a destructive action.
    pub fn options_with_unexpected_values(&self) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(name, value)| {
                value.is_some()
                    && !VALUED_WORD.contains(&name.as_str())
                    && !VALUED_NAME.contains(&name.as_str())
            })
            .map(|(name, _)| self.as_typed(name))
            .collect()
    }

    /// The formats asked for, among the ones a caller offers, when more than
    /// one was given — `None` when at most one was.
    ///
    /// `--csv`, `--json` and `--m3u` each name a complete answer to "give me
    /// this selection" on their own; two of them together do not merge into a
    /// third format, they name two different files for the same question, and
    /// picking one over the other silently — the way `--m3u --csv` used to
    /// print the playlist and drop the CSV without a word — is a wrong answer
    /// standing in for a missing one. Not every command offers every format
    /// (`search` never writes a playlist; `stats` only ever answers in JSON),
    /// so the caller passes exactly the formats *it* supports, and only those
    /// are named back.
    pub fn output_conflict(&self, formats: &[&str]) -> Option<String> {
        let given: Vec<String> = formats
            .iter()
            .filter(|f| self.has(f))
            .map(|f| format!("--{f}"))
            .collect();
        if given.len() < 2 {
            return None;
        }
        Some(format!(
            "{} ask for different outputs. Pick one.",
            join_and(&given)
        ))
    }

    /// Options the program knows nothing about, each in the spelling it was
    /// typed in.
    ///
    /// The caller refuses them. It used to warn and carry on, so
    /// `aede albums --limite=5` put one line on the error stream and the whole
    /// unlimited listing on the standard one — a wrong answer rather than a
    /// missing one, and the answer is the half that gets read. Every other
    /// silent acceptance in this program has been closed the same way; this was
    /// the last one open, and the only one whose own comment claimed it was
    /// handled.
    pub fn unknown_flags(&self, accepted: &[&str]) -> Vec<&str> {
        self.flags
            .keys()
            .filter(|k| !accepted.contains(&k.as_str()))
            .map(|k| self.as_typed(k))
            .collect()
    }

    /// The option as the user wrote it, dashes included.
    ///
    /// `-o` and `--output` are one option, and an error naming the second when
    /// the first was typed sends the reader hunting for something they never
    /// wrote. Same rule as the role names: what is shown is what was accepted.
    fn as_typed<'a>(&'a self, name: &'a str) -> &'a str {
        self.spellings.get(name).map(|s| s.as_str()).unwrap_or(name)
    }
}

fn unsigned_decimal(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

fn seek_milliseconds(raw: &str) -> Option<u64> {
    fn seconds(raw: &str, within_minute: bool) -> Option<u64> {
        let (whole, fraction) = raw
            .split_once('.')
            .map_or((raw, None), |(whole, fraction)| (whole, Some(fraction)));
        let whole = unsigned_decimal(whole)?;
        if within_minute && whole >= 60 {
            return None;
        }
        let fraction = match fraction {
            None => 0,
            Some(fraction) if fraction.len() <= 3 => {
                unsigned_decimal(fraction)? * 10u64.pow(3 - fraction.len() as u32)
            }
            Some(_) => return None,
        };
        whole.checked_mul(1_000)?.checked_add(fraction)
    }
    // Four components already make the time invalid; do not allocate for an
    // arbitrarily long sequence of separators in a malformed argument.
    let components = raw.split(':').take(4).collect::<Vec<_>>();
    match components.as_slice() {
        [value] => seconds(value, false),
        [minutes, value] => unsigned_decimal(minutes)?
            .checked_mul(60_000)?
            .checked_add(seconds(value, true)?),
        [hours, minutes, value] => {
            let minutes = unsigned_decimal(minutes)?;
            if minutes >= 60 {
                return None;
            }
            unsigned_decimal(hours)?
                .checked_mul(3_600_000)?
                .checked_add(minutes * 60_000)?
                .checked_add(seconds(value, true)?)
        }
        _ => None,
    }
}

/// Joins names the way a sentence does: "one" is that one word, "one and
/// two" needs no comma, and only three or more get the Oxford list.
fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        _ => {
            let (last, rest) = items.split_last().expect("checked above");
            format!("{} and {last}", rest.join(", "))
        }
    }
}

/// The known option closest to what was typed, when one is close enough.
///
/// Levenshtein distance, bounded by a third of the length: `--limite` is
/// `--limit` misspelled, `--json` is not `--label` misspelled. A suggestion
/// that fires on everything is noise; one that never fires costs a round trip
/// through the help for a dropped letter.
pub fn nearest(typed: &str, known: &[&str]) -> Option<String> {
    let typed = typed.trim_start_matches('-');
    let bound = (typed.chars().count() / 3).max(1);
    known
        .iter()
        .map(|option| (distance(typed, option), *option))
        .filter(|(d, _)| *d <= bound)
        .min_by_key(|(d, option)| (*d, option.len()))
        .map(|(_, option)| format!("--{option}"))
}

/// Levenshtein distance, two rows at a time.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != cb);
            current[j + 1] = substitute.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
