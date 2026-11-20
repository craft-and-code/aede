# Measure the DSP with Room EQ Wizard

The Aède bench uses Room EQ Wizard (REW) reference signals to compare filter response, measure control latency and locate discrepancies before changing the engine. REW generates the signals and helps inspect captures. Aède runs the DSP and Phémios drives playback for interactive tests. [Room EQ Wizard](https://www.roomeqwizard.com/)

## Follow the signal through the bench

1. Generate and export a reference WAV in REW. The bench uses sweeps, sine waves, square waves and multitone signals.
2. Render the same file with the chosen DSP profile. Keep the original file, the processed PCM and the profile settings.
3. Play the signal through the Apogee Duet 3 and capture its line inputs. A separate digital capture through BlackHole checks the player's output.
4. Align the excerpts, compensate for fixed loopback gain using a neutral capture, and compare the waveforms to the digital reference. Repeat the captures and retain timestamps to distinguish a filter change from a discrepancy in the hardware path.

![Two waveform comparisons. The +6 dB bell nearly doubles the sine amplitude. The low-pass filter rounds the square-wave edges. The captured Duet waveform follows the digital DSP output.](../../site/assets/audio/rew-dsp-waveforms-en.png)

The plots use the left channel of the 48 kHz captures. Blue shows the original REW file, dashed orange the PCM rendered by the DSP, and green the analog return from the Duet. Time alignment and calibration compensate for the measurement path. The filter's effect on amplitude remains visible.

## Results from the measurement campaign

| Check | Bench result |
| --- | --- |
| Filter response | 69 of 69 digital renders met the bench criteria, from 44.1 to 192 kHz. |
| Analog loopback | Maximum difference of 0.005 dB between analog and digital response relative to neutral, for the tested corrections at 48 kHz across 20 Hz–20 kHz. |
| Response with a 500 ms reserve | On the Duet at 96 kHz, median delay fell from 509.3 to 49.4 ms for EQ and from 557.0 to 59.7 ms for preamp. Onset is measured at the first 1% of a 6 dB level change. |
| Neutral digital playback | 9,216,000 24-bit PCM values reproduced exactly at 96 kHz through BlackHole at unity gain. |
| Duet continuity | No phase step across 15 captures at a settled 96 kHz. Direct openings after a 48-to-96 kHz switch reproduce the intermittent step, including with the Apogee utilities closed. |

The comparison helped move EQ and preamp closer to the output while preserving the receiving reserve. It also helped shorten the preparation of long impulse responses and isolate a transient in the Duet path. These results apply to the Mac, measurement paths and engine versions tested. Analog loopback measures the interface and conversion path. Room or loudspeaker measurements require their own protocol.

For the other processing stages, see [the DSP introduction](start.md) and [playback continuity](continuity.md).
