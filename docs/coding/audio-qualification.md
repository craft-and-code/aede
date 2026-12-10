# Audio-chain software qualification

Explicit silent experiments complement the DSP numerical, codec, integer and DoP regressions. They never open a sound device, change playback settings or write source files. They use the production decoder, `PlaybackSession`, speaker mapping, PCM queue and `DeviceSample` converter. Receiver/OS conversion, acoustic latency and physical bit-perfect delivery require separate captures.

## Whole-chain and process measurements

```sh
cargo build -p aede-audio --example qualify_chain --release --locked --offline --features diagnostic-bench,realtime-audit,loudness
python3 tools/qualify-audio.py --binary target/release/examples/qualify_chain --output /tmp/audio-idle.json
python3 tools/qualify-audio.py --binary target/release/examples/qualify_chain --stress --output /tmp/audio-load.json
```

The matrix renders one second at 44.1/48/88.2/96/176.4/192/352.8/384 kHz, mono/stereo/rear 5.1/side-and-rear 7.1, with neutral or linked true-peak protection. Its 997-Hz signal has a 0.95 peak; no sound is emitted. Its float64 WAV retains the selected clock and mask. Creation is excluded from chain timings, but included in process/resource measurements. `--input FILE` benchmarks an explicitly selected real codec; the executable also accepts `--input FILE --profile JSON`. Defaults retain the decoded rate/layout and use a float64 software sink; only explicit settings can request another clock/layout. The standalone `--input FILE --profile JSON` experiment admits the profile's explicit `render.output_rate` as its software output clock; without it the source clock is retained. Phémios' paused benchmark instead supplies the device clock actually captured by its renderer. This does not change output negotiation. Frame-limited reads report `complete: false`. `--max-realtime-ratio 1` makes the developer runner fail when aggregate processing exceeds the audio duration; it does not certify callback deadlines.

Reports separate opening, packet decoding, DSP, queue/final conversion and drain. Block percentiles exclude packet decoding; aggregate decoding remains visible. Unix `wait4` measures the exact experiment child, excluding Cargo and the two optional CPU/memory/file load workers. Unsupported platforms return unavailable process metrics. Allocation observations cover the experiment thread, fixture/report included; outstanding bytes are not RSS or a leak verdict. The load workers use disposable files; they do not scan actual catalogues or contact providers.

Read-only whole-application observation is separate:

```sh
python3 tools/qualify-audio.py --observe-pid 1234 --observe-pid 1235 --seconds 30 --output /tmp/audio-processes.json
```

Supply client/engine PIDs explicitly. macOS/Linux `ps` provides cumulative CPU/RSS without command arguments or source paths. Replaced identities or reset counters fail observation. Summed sampled RSS includes UI/workers, can double-count shared pages and can miss peaks between 250-ms samples; it is not isolated DSP heap usage. One core is 100% CPU. Applications are never started or restarted; physical latency remains unavailable.

Phémios' paused-profile benchmark additionally runs one second of synthetic float64 WAV at the captured PCM rate/layout, using the final word representation actually opened by the device. Source/account/profile cancellation remains enforced. An unobserved TV converter does not borrow a previous device format. This WAV experiment excludes the recording's compressed codec, measured normalization, album-specific correction, crossfade, network, OS mixer and hardware; use explicit-file experiments and physical captures for those distinct scopes.

## Single-process endurance bench

```sh
python3 tools/qualify-audio.py --binary target/release/examples/qualify_chain --endurance-seconds 28800 --max-realtime-ratio 1 --checkpoint /tmp/audio-endurance-progress.json --output /tmp/audio-endurance.json
# Use distinct report paths for a second campaign with --stress.
```

This explicit silent macOS/Linux harness cycles the same 64 clock/layout/protection cases in one long-lived child process for 1–86400 wall-clock seconds. Each case creates, decodes, drains and retires a real shared session and queue. Each one-second case must emit the expected frame count from its first cycle, independently of the repeatability baseline. It compares formats and a deterministic final-word fingerprint against that case's first result; incomplete streams, lost/extra frames, guarded invalid samples, changed words/clocks/speakers or stalled cases fail. The `fingerprintScope: final_device_words` observation covers the actual queue output, mono mapping and final `DeviceSample` word conversion, retaining every native integer/float word bit. The reported output frame count comes from those written words, with producer/consumer agreement checked. The runner refuses older endurance executables without this final-word observation rather than accepting a pre-conversion fingerprint. The fingerprint is a repeatability check, not a cryptographic integrity proof. Its work is outside block/conversion/drain timings, but remains included in whole-child CPU and wall time. The result records coverage and repetitions per case; a very short smoke run may not cover the whole matrix. This exercises repeated session lifecycles, not a continuously open physical driver, real-time pacing or network receiver.

The parent samples only that child's RSS once per second and retains bounded aggregates, never an expanding sample list. After 30 seconds of warmup and at least two warm samples, a configurable `--max-rss-growth-mib` budget (64 MiB by default) compares the subsequent peak against the warm baseline. A short run reports the memory budget unavailable. Exact-child CPU/peak RSS still use `wait4`; load workers and Cargo are excluded. Resident allocator retention is not by itself a leak diagnosis. Avoid concurrent builds when comparing throughput campaigns; other system activity can delay any software block. A configured throughput or memory budget breach returns nonzero and remains visible in the report.

`--checkpoint` reserves a new path and replaces only its own intermediate report atomically. Interruption/failure preserves that report with an explicit unfinished state; the owned child and synthetic load workers are reaped. Existing reports are not overwritten. Final reports include the slowest case and format, maximum processing/audio ratio and block time, bounded allocation high-water mark, exact process resource scope and unqualified hardware flags. Separate integer/DoP regressions remain authoritative for bypass paths; the PCM endurance matrix neither enables DSP on them nor claims hardware bit-perfect acceptance. Multi-hour campaigns with actual device/source changes, catalogue scans, artwork and real receivers remain separate target-runtime acceptance.

## Real-time regression checks

```sh
python3 tools/check_realtime_tests.py
python3 tools/check-realtime.py
cargo test -p aede-audio --all-features --locked --offline
```

The opt-in `realtime-audit` feature supplies a transparent System allocator and non-nestable thread-local scopes. Only test/profiling executables install it. Successful allocations/reallocations/releases are counted without logging, mutexes or heap storage inside the allocator. Unsafe delegation preserves the System pointer/layout contract; ordinary clients do not enable this feature.

Tests scope actual PCM callbacks in all twelve CPAL formats and mono/stereo/six/eight-channel buses through active/muted/paused/failed/EOF conditions. They also audit exact PCM32 preparation and DoP rendering, checking original low bits and marker phase. Phémios installs the same allocator only in its test executable and audits its real callback, including meters/transport, in stereo/5.1/7.1.

Final-conversion regressions additionally retain 100,000 deterministic PCM32 words in signed/unsigned 32/64-bit storage and float64, without consuming dither. Float64 mapping retains signed zero, subnormals and adjacent representable values. Actual ordinary PCM callbacks retain all PCM32 words and channel order on one-to-eight-channel buses across uneven calls and Pause; this software identity check does not admit CPAL as a strict hardware route. The polled DoP driver is exercised with zero/odd partial acceptances for all three integer carriers at DSD64/128/256/512 clocks, checking every payload, storage padding/sign extension, marker and accepted source prefix. Simulated acceptance does not establish a physical driver's supported rates.

The source tripwire rejects direct allocation, blocking and I/O in reviewed callback bodies; missing/renamed bodies fail. Narrowly named fixed-buffer meter writers remain admitted. This is a conservative regression aid, not a Rust call-graph/lock-freedom proof. Runtime counts observe transitive allocation calls. Both root gates execute tool tests/tripwires; the all-feature audio suite executes the allocator checks. `--phemios /path/to/checkout` includes the client callback source. Scheduling, long sessions and actual concurrent scans/artwork/network operations still require target-runtime campaigns.

## True-peak throughput without signal reduction

The linked limiter retains its eight interpolation phases, 64 taps per phase, independent output verification, five-millisecond preview, release and ceiling reserve. Phase-adjacent coefficient storage lets the compiler vectorize independent float64 accumulators without reassociating their multiply/add order. Mirrored delay lines preserve this order without shifting history. Reconstruction skips a channel only once its whole delay is silent, including padded speaker slots in a multichannel bus. Repeated attack patches traverse the contiguous portions of a separate gain ring; their clock-dependent fractions are prepared once. Limiter diagnostics convert observed linear levels to dB on request, preserving the successful block boundary for peak publication. Dedicated original-integer and DoP admission/rendering do not enter this processor.

```sh
cargo run -p aede-dsp --example profile_limiter --release --locked --offline -- --seconds 1 --repeats 3
```

The focused CSV experiment isolates detector/limiter work at 384 kHz with eight channels, quiet/coherent/independent/transient/rising signals and 1024-frame calls. Generation and output hashing are outside stage timers. The rising case deliberately keeps submitting lower gain targets. Output hashes are regression probes, not cryptographic or acoustic fidelity certification. Detector rows expose the linear peak's bits; limiter rows expose dB peak/reduction bits. Compare identical builds/configurations before and after a change. Individual block maxima include OS scheduling and do not establish hard deadlines.

A scalar reconstruction oracle compares every returned peak bit in mono/stereo/six/eight-channel streams, including finite tails. A retained pre-optimization tuple-buffer/indexed-attack reference additionally compares every limiter output word and all four statistics bit for bit: one through eight channels, 8/44.1/88.201/384 kHz, the minimum/default/maximum ceilings, short sources around detector/latency boundaries and repeated ring wraps. Empty submissions, rejected batches with valid prefixes, split blocks and repeated EOF must retain identical histories/results. High-rate linked-envelope regressions retain frame count, quiet float64 low bits, independent speaker levels and block-split equality. An allocation scope also checks the prepared eight-channel limiter's actual steady processing.

## Numerical qualification and official references

Resampling regressions compare complete/split stereo, six/eight-channel streams in both quality profiles at common and uncommon rate ratios, retaining exact programme-frame counts. Independent mono references bound channel differences to 128 float64 epsilons: Rubato's multichannel cubic sinc combines coefficients before the dot product, whereas mono interpolates the dot products. A separate low-difference probe detects float32 collapse. Synthetically advanced cumulative clocks reproduce intermediate-product saturation and input-counter overflow without running years of audio; the corrected converter retains the final frame and refuses unrepresentable clocks before changing state. This is arithmetic qualification, not a long-duration device trial.

Source-transition regressions compare complete output words/completions with and without refused successor gains, source clocks or filters on stereo/eight-slot buses. A refused compatible gain also retains the original EQ history through the next valid visit. Speaker-profile admission distinguishes rear/side 5.1 despite equal counts, retains the center-mono alias, and rejects disabled low-level filter requests before retirement. Live adapters ignore disabled stereo/5.1/7.1 correction settings and preserve neutral float64 input words.

A sparse 1,025-tap stereo FIR transition is independently compared with direct time-domain convolution after the retained history has rolled over at a non-partition-aligned source position. At 44.1/384 kHz, the reference bounds every transition/tail sample to 128 float64 epsilons, keeps the unprocessed prefix word-exact, and checks complete causal tails, clocks and frame counts. Single-frame and irregular bulk submissions retain identical words, including after an invalid block with a valid prefix is refused. This finite-support reference does not establish infinite-past IIR equivalence or physical-output identity.

Existing FFmpeg, analytic EQ/true-peak/resampling and neutral PCM32/multichannel regressions remain intact. Added final-sink checks retain PCM32 low words and float64 significant bits. DSD listening checks compare coherent tone gain/residual using independent first/second-order one-bit modulators at DSD64/128/256/512. A separately checked 257-tap Blackman measurement low-pass isolates the audio-band residual. The -40/-60 dB synthetic floors reflect these low-order modulators, not commercial DSD quality or DAC specifications. Original bytes and exact output frame counts remain checked. These DSD-to-PCM experiments do not enter or alter DoP.

Official EBU files are not included or fetched by ordinary tests. The official v5 ZIP returned HTTP 403 here; execution of that archive remains unqualified. Obtain the [test set](https://tech.ebu.ch/publications/ebu_loudness_test_set) separately for internal R&D under its [use restrictions](https://tech.ebu.ch/files/live/sites/tech/files/shared/testmaterial/use%20of%20EBU%20AUDIO%20test%20sequences.pdf). Place a manifest beside the selected original files:

```json
{
  "version": 1,
  "cases": [
    { "file": "official-integrated-reference.wav", "integratedLufs": -23.0, "toleranceLu": 0.1 },
    { "file": "official-peak-reference.wav", "truePeakDbtp": -6.0, "underReadDb": 0.4, "overReadDb": 0.2 }
  ]
}
```

The filenames are placeholders: choose corresponding cases/targets from [Tech 3341](https://tech.ebu.ch/publications/tech3341). Run `tools/qualify-audio.py --binary … --ebu-manifest /private/references/manifest.json`. Missing/unavailable measures fail; SHA-256 before/after binds each result to unchanged bytes. The source meter retains its actual layout/high-rate limits. This runner does not qualify momentary/short-term/LRA displays, silently fold unsupported layouts or claim complete EBU compliance. Credit executed official sequences as © EBU in resulting reports.

## Host evidence

Before the true-peak optimization, the largest processing/audio ratio in the 64-case matrix was about 1.07 without synthetic load workers and 1.02 with them. Repeating the optimized release matrix on the same host measured maxima of 0.500/0.524, both at 384 kHz/7.1 with linked protection. Every case met an explicit 0.8 processing/audio budget and retained clock, speaker mask and programme frame count. Mono uses the same internal stereo processing/final averaging as the native client, while its source and final report remain one channel. Exact child peak RSS was about 30/27 MiB, fixture/report included.

Three one-second repetitions of the focused limiter experiment retained the pre-optimization output fingerprints, peak/reduction words and frame counts for its four original signals. Median limiter processing fell from roughly 888–1239 ms to 382–611 ms, depending on signal. The extra rising-target stress case took 735–757 ms per audio second. Source-generation/sink overhead and those signals differ from the full decode/session/queue matrix; do not combine their timings. Selected real FLAC32, multichannel ALAC and float64 Matroska qualification remains separate. These short software runs do not establish physical fidelity, acoustic latency, hard scheduling deadlines, whole-App endurance or Windows/Linux execution acceptance. Installed applications need a native rebuild to pick up the shared library.
