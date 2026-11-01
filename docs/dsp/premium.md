# DSP Premium: future directions

This is a product/research proposal, **not implemented Premium commands or an approved release contract**. Pricing, entitlement, dates and final feature scope remain undecided. The current processing is documented in the other DSP pages and remains distinct from these ideas.

## First priorities under consideration

| Proposal | What it would allow | Work needed before delivery |
| --- | --- | --- |
| Automatic per-device profiles | Associate a saved profile with each headphone/speaker/output device. | Device identity, association and switching policy. Shared named presets, versioned import/export and validation already exist. |
| Multi-position room correction | Combine several listening positions and extend correction beyond relative magnitude. | Multi-position aggregation, phase/IR design and acoustic validation. Single-speaker magnitude import/capture, optional microphone calibration and guided PEQ preview/application already exist. |

**Q** describes how narrow a parametric filter is. An **impulse response** is a filter's time-domain description; convolution applies it to the music. Such filters need measured/provenanced inputs rather than a claim that any downloaded curve improves sound.

## Other research ideas

Headphone-model EQ depends on measurement provenance, licensing and individual fit. Parametric equalization, convolution, crossfeed, true-peak protection and native DSP crossfade are now implemented source features in [Phémios native effects](effects.md); prepared AutoEq import/search and shared presets also exist. Their existence does not settle Premium entitlements; the CLI uses the shared profile/preset contract.

Night-mode compression could reduce loud/quiet contrast for specific listening situations. Source-channel routing/gain/polarity/delay/EQ/IR and native PCM output through 7.1 are implemented in source. Bass-management crossovers, multi-position correction and hardware/acoustic qualification remain separate work.

Dynamic EQ/loudness compensation, mid/side width, time stretch/pitch and binaural/spatial rendering have additional perceptual/CPU/data requirements. They remain research candidates. No current CLI/API option activates them. The existing [native PCM transport](../server/playback.md) reuses the current DSP; delivering a future effect through it would require explicit settings and validation. Transport itself is not a Premium DSP effect, and original-file Subsonic transfers do not apply server processing.

## How future features should be validated

Keep an explicit bypass; never modify files/tags. Measure response, stability, aliasing, sample/true peaks, loudness scopes, processing joins and block-size invariance. Show actual stage/latency/profile status. Listening preference and fidelity claims require listening validation, not only attractive curves. Hardware joins and NAS budgets still require target testing even for the present foundation.

The [DSP product proposal](../design/dsp-product-proposal.md) records the detailed research, proposed priorities and source library. It is the reference for future updates; percentages there are planning estimates, not measured quality or availability guarantees.
