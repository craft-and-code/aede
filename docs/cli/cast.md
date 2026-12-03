# Cast a selection to a network player

```sh
aede cast /path/to/album --protocol slimproto --bind 192.168.1.10 --device 192.168.1.20 --device-volume 20
aede cast /path/to/album --protocol upnp --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
aede cast /path/to/album --protocol openhome --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
aede cast /path/to/album --protocol googlecast --bind 192.168.1.10 --device 192.168.1.20 --device-certificate VERIFIED_RECEIVER_SHA256
```

`--protocol`, `--bind` and `--device` are mandatory. SlimProto takes the expected player's IP; UPnP/OpenHome take its description URL, available through [`devices`](devices.md). SlimProto players must connect to Aède, normally at TCP port 3483; `--port N` changes it. `--device-volume 0..100` explicitly sets SlimProto linear digital gain; default preserves the device's gain, which can be muted on a fresh Squeezelite process. Other protocols reject these options. `--replace` authorizes replacing an existing OpenHome playlist or active Cast session; UPnP/SlimProto refuse it.

Google Cast accepts an exact receiver IPv4, optionally with its control port (8009 by default), and requires `--device-certificate SHA256`. Observe the certificate through [`devices --protocol googlecast --device IP`](devices.md), independently identify the receiver on a trusted LAN, then supply its 64 hexadecimal SHA-256 digits without colons. `VERIFIED_RECEIVER_SHA256` above is a placeholder. Discovery/inspection does not establish trust; a different certificate refuses playback. This experimental profile retains receiver volume and refuses incompatible formats rather than transcoding them. See the [Cast profile and limits](../server/devices.md#google-cast).

A file, folder, M3U/M3U8, collection or catalogued artist/album/track selects 1–64 ordered occurrences, including intentional duplicates. Without `--dsp-profile FILE`, original encoded files are sent directly: no DSP, WAV preparation, rate conversion or word reduction. `--original` makes that choice explicit and cannot be combined with a DSP profile. Connection and receiver buffering still take time. Unsupported advertised formats are refused.

`--dsp-profile FILE` selects the complete shared float64 session and prepares private WAV renditions before receiver startup. The source clock and known multichannel speakers are retained unless the profile explicitly changes the clock. Integer sources up to 24 bits use PCM24, integer32 sources use PCM32, and floating PCM sources use IEEE float64 WAV. A receiver outside that format/precision/layout profile refuses the rendition; there is no silent PCM24/stereo fallback. WAV sizes and byte ranges include RIFF alignment while programme frame counts exclude padding. Each rendition is bounded to 1 GiB and the retained queue to 4 GiB, with block-bounded RAM and normal cancellation/failure cleanup.

The finite controller has no repeat/shuffle/seek command or inferred listening history. Keep Aède running; Ctrl-C requests Stop and ends the temporary media session. Completed OpenHome entries can remain on the device with URLs that expire when Aède exits.

Read the [device guide](../server/devices.md) before trying a new renderer: it covers native SlimProto codec/rate limits, stopped-device/playlist policies, LAN/capability boundaries and the experimental community test procedure. Gapless, multiroom and complete device-control support are not established.
