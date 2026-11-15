//! Opt-in timing of a real acknowledged history write against a disposable fixture.

use super::*;
use aede_core::accounts::{self, Accounts};

struct Fixture {
    state: ApiState,
    accounts: Accounts,
    source: TrackSource,
    personal_path: PathBuf,
    account_path: PathBuf,
}

fn fixture() -> Fixture {
    let directory = PathBuf::from(
        std::env::var_os("AEDE_HISTORY_BENCH_DIR").expect("disposable benchmark fixture path"),
    )
    .canonicalize()
    .expect("existing fixture directory");
    let source_path = directory.join("selected.wav");
    let reference = EntityRef::new(EntityKind::Track, source_path.to_str().unwrap());
    let catalogue_path = directory.join(store::sqlite::FILE);
    let indexed = store::sqlite::browse::Reader::open(&catalogue_path)
        .expect("open SQLite fixture")
        .expect("catalogue fixture");
    assert_eq!(indexed.count("track").expect("track count"), 1_000_000);
    let source = source_from_catalog(
        &indexed.track_source(&reference).expect("read exact source"),
        &reference,
    )
    .expect("catalogued fixture WAV");
    validate_source(&source).expect("current fixture WAV");
    drop(indexed);

    let account_path = accounts::accounts_path(&directory);
    let personal_path = user::user_path(&directory);
    assert!(
        !account_path.exists() && !personal_path.exists(),
        "fixture must have no personal data"
    );
    let accounts = Accounts::bootstrap("benchmark", "a long synthetic passphrase", 10).unwrap();
    accounts::save(&accounts, &account_path).expect("save disposable account");
    let mut state = crate::test_support::sample_state();
    *state.catalog.blocking_write() = None;
    *state.loaded_stamp.blocking_write() = crate::runtime::storage_stamp(&catalogue_path);
    state.data_dir = directory;
    Fixture {
        state,
        accounts,
        source,
        personal_path,
        account_path,
    }
}

impl Fixture {
    fn owner(&self) -> &aede_core::accounts::Account {
        self.accounts.find("benchmark").unwrap()
    }

    fn record(&self, at: u64) -> ListenRecord {
        let (captured, _) = auth::start_session(&self.state, &self.accounts, self.owner()).unwrap();
        ListenRecord {
            state: self.state.clone(),
            captured,
            listens: vec![history::Listened {
                index: 0,
                source: self.source.clone(),
                started_at: at,
                ms_played: 1_000,
                position_ms: 1_000,
                completed: true,
                started_stamp: 1,
                heard: vec![[0, 1_000_000]],
                end_us: Some(1_000_000),
            }],
        }
    }

    fn read(&self) -> UserData {
        user::load(&self.personal_path)
            .expect("read saved history")
            .expect("saved history is present")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.personal_path.exists() {
            fs::remove_file(&self.personal_path).expect("remove disposable history");
        }
        fs::remove_file(&self.account_path).expect("remove disposable account");
    }
}

#[test]
#[ignore = "requires the external million-track playback-history fixture"]
fn persist_million_track_catalogue() {
    let fixture = fixture();
    let record = fixture.record(aede_core::clock::now_seconds());
    for run in 1..=3 {
        let started = Instant::now();
        let outcome = record.persist().expect("history write completes");
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        assert!(!outcome.failed);
        assert_eq!(outcome.saved, vec![0]);
        let data = fixture.read();
        assert_eq!(data.plays.len(), 1);
        assert_eq!(data.plays[0].track, fixture.source.reference);
        assert_eq!(data.plays[0].owner, fixture.owner().id);
        assert_eq!(data.plays[0].ms_played, 1_000);
        assert!(data.plays[0].completed);
        assert_eq!(data.counts[0].native_ms, Some(1_000));
        fs::remove_file(&fixture.personal_path).expect("remove disposable history");
        println!("history_ms run={run} value={elapsed_ms:.3}");
    }
}

fn seeded_history(fixture: &Fixture, end: u64) -> UserData {
    let mut data = UserData::default();
    for id in 1..=10_000 {
        data.record_play(Play {
            owner: fixture.owner().id.clone(),
            track: EntityRef::new(
                EntityKind::Track,
                format!("/aede-benchmark/Album {:06}/Track {id:07}.flac", id / 12),
            ),
            at: end - (10_001 - id) * 1_200,
            ms_played: if id % 3 == 0 { 45_000 } else { 240_000 },
            position_ms: None,
            completed: id % 3 != 0,
        });
    }
    assert_eq!(data.plays.len(), user::HISTORY_LIMIT);
    assert_eq!(data.counts.len(), 10_000);
    let references = data
        .counts
        .iter()
        .map(|count| count.track.clone())
        .collect::<Vec<_>>();
    let catalog =
        store::sqlite::browse::Reader::open(&store::catalog_path(&fixture.state.data_dir))
            .expect("open indexed fixture")
            .expect("catalogue fixture")
            .track_sources(&references)
            .expect("load the existing files' identity evidence");
    aede_core::user::reconcile(&mut data, &catalog);
    assert_eq!(data.track_identities.len(), 10_000);
    data
}

#[test]
#[ignore = "requires the external million-track playback-history fixture"]
fn home_statistics_million_track_catalogue() {
    use aede_core::home_statistics::{Options, report};

    let fixture = fixture();
    let now = aede_core::clock::now_seconds();
    let seed = seeded_history(&fixture, now);
    let owner = &fixture.owner().id;
    let path = store::catalog_path(&fixture.state.data_dir);
    let started = Instant::now();
    let full = store::load(&path).unwrap().unwrap();
    println!(
        "home_catalogue_load_ms={:.3}",
        started.elapsed().as_secs_f64() * 1000.0
    );
    for (label, data) in [("empty", UserData::default()), ("populated", seed)] {
        for run in 1..=3 {
            let started = Instant::now();
            let mut previous = data.clone();
            aede_core::user::reconcile(&mut previous, &full);
            let expected =
                report(&full, &previous, owner, Some(10), now, Options::default()).unwrap();
            let full_us = started.elapsed().as_micros();
            let started = Instant::now();
            let indexed = store::sqlite::browse::Reader::open(&path).unwrap().unwrap();
            let evidence = indexed
                .home_statistics_evidence(&data, owner)
                .unwrap()
                .unwrap();
            let actual =
                report(&evidence, &data, owner, Some(10), now, Options::default()).unwrap();
            let indexed_us = started.elapsed().as_micros();
            assert_eq!(actual, expected);
            println!(
                "home_metrics case={label} run={run} full_us={full_us} indexed_us={indexed_us} tracks={}",
                evidence.tracks.len()
            );
        }
    }
}

#[test]
#[ignore = "requires the external million-track playback-history fixture"]
fn persist_populated_million_track_catalogue() {
    use std::sync::Barrier;

    let fixture = fixture();
    let now = aede_core::clock::now_seconds();
    let seed = seeded_history(&fixture, now);
    let owner = &fixture.owner().id;
    let source = &fixture.source.reference;
    for writers in [1, 4] {
        for run in 1..=3 {
            user::save(&seed, &fixture.personal_path).expect("reset identical private history");
            if writers == 1 && run == 1 {
                let length = fs::metadata(&fixture.personal_path).unwrap().len();
                println!("history_seed_bytes={length}");
            }
            let records = (0..writers)
                .map(|offset| fixture.record(now - writers + offset))
                .collect::<Vec<_>>();
            let ready = Barrier::new(records.len() + 1);
            let (wall, results) = std::thread::scope(|scope| {
                let workers = records
                    .iter()
                    .map(|record| {
                        let ready = &ready;
                        scope.spawn(move || {
                            ready.wait();
                            let started = Instant::now();
                            let result = record.persist();
                            (record.listens[0].started_at, started.elapsed(), result)
                        })
                    })
                    .collect::<Vec<_>>();
                let started = Instant::now();
                ready.wait();
                let results = workers
                    .into_iter()
                    .map(|worker| worker.join().unwrap())
                    .collect::<Vec<_>>();
                (started.elapsed(), results)
            });
            let mut saved = Vec::new();
            let mut busy = 0;
            for (at, elapsed, result) in results {
                let status = match result {
                    Ok(outcome) => {
                        assert!(!outcome.failed);
                        assert_eq!(outcome.saved, vec![0]);
                        saved.push(at);
                        "saved"
                    }
                    Err(failure) if failure.message == StreamFailure::HISTORY_BUSY.message => {
                        busy += 1;
                        "busy"
                    }
                    Err(failure) => panic!("unexpected history failure: {}", failure.message),
                };
                println!(
                    "writer_ms writers={writers} run={run} status={status} value={:.3}",
                    elapsed.as_secs_f64() * 1000.0
                );
            }
            saved.sort_unstable();
            assert!(!saved.is_empty());
            assert_eq!(saved.len() + busy, writers as usize);
            let data = fixture.read();
            let new = data
                .plays
                .iter()
                .filter(|play| &play.track == source)
                .collect::<Vec<_>>();
            assert_eq!(new.iter().map(|play| play.at).collect::<Vec<_>>(), saved);
            assert!(
                new.iter().all(|play| {
                    &play.owner == owner && play.completed && play.ms_played == 1_000
                })
            );
            assert_eq!(data.plays.len(), user::HISTORY_LIMIT);
            assert_eq!(data.counts.len(), seed.counts.len() + 1);
            assert_eq!(data.play_count(owner, source), saved.len() as u32);
            assert!(data.counts.iter().any(|count| {
                &count.owner == owner
                    && &count.track == source
                    && count.completed_count == saved.len() as u32
                    && count.native_ms == Some(1_000 * saved.len() as u64)
            }));
            assert_eq!(&data.counts[..seed.counts.len()], seed.counts.as_slice());
            assert!(data.track_identities.len() >= seed.track_identities.len());
            println!(
                "round_ms writers={writers} run={run} saved={} busy={busy} value={:.3}",
                saved.len(),
                wall.as_secs_f64() * 1000.0
            );
        }
    }
}
