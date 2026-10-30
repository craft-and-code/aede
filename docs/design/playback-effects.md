# Optional shared PCM playback effects

The shared `aede-dsp::effects` module supplies fixed preventive attenuation, a linked stereo true-peak protector, a selectable parametric equalizer, partitioned FIR convolution and a moderate headphone crossfeed. Phémios captures one profile when its native music output opens. These effects are optional; old profiles, without-effects PCM and original-bit DoP do not activate them. They are playback operations, never changes to source files, tags or FlacCompagnon measurements. The CLI and FlacCompagnon preview do not acquire new effect controls merely by sharing the crate.

## Source evidence and fixed gain

`aede-core::playback::preventive` reuses successful attributed FlacCompagnon reports with matching catalogue path, size, modification time and current decoder provenance. A clipping-only report can supply true peak without LUFS. The larger of valid true peak and stored sample peak is retained. Unknown, stale or failed measurements remain unknown; no pre-play full-file analysis or automatic sidecar write is performed. Eligibility follows the existing catalogue identity contract, not a cryptographic identity proof.

Album scope uses one maximum only when every retained release member has a current peak. Otherwise its peak stays unknown. The server sends this linear peak multiplied by its actual normalization gain; normalization is not applied twice. Loudness normalization and overload prevention are separate decisions. A DSD listening-clock preference segregates evidence only for DSD sources; it must not discard ordinary PCM normalization or preventive peak reports.

For source peak P, conservative filter amplification B and intentional preamp A dB, the additional fixed gain is `min(0, C - 20 log10(P B) - A)`. Missing peak evidence uses P = 1. The tone stage retains its existing positive-shelf reserve. B includes the equalizer impulse-response bounds at the actual output clock, the FIR maximum channel L1 norm and the crossfeed impulse-response bound, each floored at one. This can attenuate substantially for demanding corrections; it does not raise quiet music or claim to predict every resampling/interpolation peak. The selected gain is fixed for a visit; complete album evidence avoids track-specific preventive changes. Final protection remains necessary.

## Processing order and protection

The native path is server normalization at the decoded source clock, then continuous client rate conversion, tone, fixed preamp/headroom, convex optional track overlap, smoothly changing local volume, parametric equalization, convolution, crossfeed and the final protector. It has no file-boundary fade or crossfade when overlap is disabled. Compatible natural joins preserve converter, FIR, crossfeed and detector histories. An explicit seek/replacement starts fresh histories. Advanced profile changes take effect at the next output opening; changing an active advanced output policy uses the existing controlled close/reopen path.

The protector estimates intersample peaks using 8x polyphase reconstruction with 64 f64 taps per phase, DC-normalized Blackman-windowed sinc coefficients and an explicit stored-sample floor. Stereo channels share one gain. Five milliseconds of preview plus the detector support allow backward attack patches; release is 100 ms. The working threshold is 0.5 dB below the selected ceiling (default −1 dBTP); preventive gain includes this reserve. A separate output detector verifies each processed block. An internal ceiling failure refuses playback rather than exposing that block. Discard an effects processor after an internal processing error. Invalid input is checked before it advances the stream.

This is a measured software ceiling before callback transport ramps, final integer TPDF quantization, the OS mixer and the DAC. It is not a mathematical guarantee for every continuous reconstruction or a hardware certification. The detector uses an independently tested longer filter rather than claiming bit-for-bit identity with the ITU example coefficients. A below-threshold constant quiet signal is unchanged after internal buffering. With protection disabled, the final sample guard remains explicit and counts interventions; a guard intervention is not described as true-peak limiting.

## Convolution and crossfeed

IR admission retains one regular WAV handle, validates the complete RIFF/chunk bounds and admits uncompressed PCM/IEEE float, mono or independent stereo, at 8–384 kHz. Limits are 1 MiB encoded and 65,536 finite taps per channel, also after adaptation. Coefficients, gain and leading silence are preserved. There is no automatic normalization, trimming, matrix routing or room measurement.

Uniform partitioned overlap-add uses 256-frame partitions and f64 512-point FFTs through the already-resolved RustFFT 6.4.1. Memory is bounded by response length and submitted block size, not programme duration. Tests compare against direct convolution. A mono IR is duplicated, not summed between speakers. A one-tap response is an exact gain fast path. Natural joins retain the whole convolution history; programme finalization emits its full causal M−1-frame tail once.

When rates differ, a finite anti-aliased windowed-sinc redistribution preserves the IR DC coefficient sum and physical passband response without treating coefficients as an ordinary audio recording. Retaining both sides adds 32/source-rate seconds of delay and lengthens the response; an over-budget adapted response is refused. Existing IR phase and delay remain intentional. Adaptation happens before output admission, outside the device callback.

Crossfeed uses the documented Bauer/bs2b first-order low-pass feed and high-shelf direct-path compensation, with the moderate 700 Hz/4.5 dB setting, unity mono DC sum and a 0–1 dry/wet control. Zero is an exact bypass. This mixes part of each opposite channel for headphones; it is not HRTF virtualization and does not preserve channel isolation when enabled. No bs2b source code is copied.

## Buffers, controls and qualification

Partitioning holds at most 255 programme frames; protection additionally holds `rate/200 + 64` frames. Internal latency does not insert startup silence or count as heard audio. IR leading delay and its final tail remain real output. The existing device ring can retain up to half a second of already processed PCM: advanced-profile volume changes are smooth but can be delayed by that queue. Pause/stop still use the callback transport transition.

Phémios keeps consumed-frame ACKs separate from prebuffering, holds final native EOF until delayed output and the causal tail are consumed, and does not advance the source cursor through the IR tail. Bounded two-visit lookahead can explicitly finalize an exceptionally short pair when it cannot retire its first visit to open a third; uninterrupted filtering over arbitrary chains of sub-filter-length files is not claimed. Ordinary album-sized joins retain history. A short-start allowance does not conceal real underruns.

Original analytic tone/shifted-bandlimited-pulse tests exercise hidden peaks up to 0.49 cycles/sample; deterministic transient/DC/phase tests compare protected output with independent `ebur128` true-peak measurements. Whole/split, exact frame attribution, direct FIR, malformed IR, stale analysis, old-engine refusal and account retirement have regressions. The official EBU test-set ZIP returned HTTP 403 in this environment and was not executed; these tests do not establish full EBU meter compliance. Synthetic release profiling exercises bounded processing without opening an audio device. Physical listening, target runtime, DAC behavior, callback scheduling under load and perceptual preference remain separate acceptance.

## Technical references

- [ITU-R BS.1770-5, Annex 2](https://www.itu.int/dms_pubrec/itu-r/rec/bs/R-REC-BS.1770-5-202311-I!!PDF-E.pdf): oversampled true-peak estimation, reconstruction and under-read limits.
- [EBU R128](https://tech.ebu.ch/docs/r/r128.pdf) and [Tech 3341](https://tech.ebu.ch/docs/tech/tech3341.pdf): programme loudness/true-peak measurement and meter qualification. The −1 dBTP playback default is a configurable product choice, not a claim that every home player must use a broadcast target.
- [Smith, DSP Guide chapter 18](https://www.dspguide.com/CH18.PDF): FFT convolution and overlap-add equivalence.
- [CamillaDSP FIR documentation](https://github.com/HEnquist/camilladsp#fir) and [JUCE convolution](https://docs.juce.com/master/classjuce_1_1dsp_1_1Convolution.html): partitioned processing, response admission and latency boundaries.
- [Bauer stereophonic-to-binaural theory](https://bs2b.sourceforge.net/): low-pass feed, compensated direct path and reference coefficients.
- [LSP stereo limiter](https://lsp-plug.in/?page=manuals&section=limiter_stereo): lookahead/oversampling and gain-shaping considerations; its implementation is not imported.

## Shared parametric bands

`aede-dsp::equalizer` owns one f64 biquad implementation over the existing `biquad` dependency. Eight neutral bands are configured by default, with master bypass off. Profiles can select 1–32 retained bands, including individual bypass, bell/low-shelf/high-shelf/high-pass/low-pass/notch shape, 10–96000 Hz frequency, ±24 dB gain where meaningful, and Q from 0.1 to 20. Reducing the selected count does not erase higher retained bands. Reset is explicit. Nonidentity active frequencies must be below the actual output Nyquist clock; they are never silently clamped.

Filter states are independent per channel and persist across complete input packets/natural joins. There is no added lookahead or artificial programme extension; terminal IIR state ends with its processing group, as with the existing tone stage. Changes use the advanced profile's controlled output reopening rather than replacing live coefficients abruptly. Flat/bypassed filters preserve sample bits exactly. Parametric equalization precedes FIR/crossfeed/final protection and never changes source analyses or files.

Headroom uses the absolute impulse-sum bound of each stable filter at the real output clock. Real/conjugate/repeated-pole envelopes include transient amplification rather than relying only on frequency-response peaks. This is deliberately conservative and can reduce gain substantially. Existing reserve budgets refuse an excessive aggregate bound. The linked protector remains the final measurement/verification stage; its hardware and continuous-reconstruction limits are unchanged. Analytic centre/corner/plateau/Q references, extreme clocks/widths, independent channel histories, packet invariance, malformed controls and independent output true-peak checks exercise the implementation without a new product dependency.
