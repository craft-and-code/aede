# Speaking other tools’ languages

## Speaking other servers' languages

The [Compatible Aède client specification](../server/compatible-aede.md) defines the current native and adapter profiles, mandatory behaviours and acceptance cases for creating or adapting a reader. The interfaces it links are the implementation target; the priorities below describe architectural direction.

The [Subsonic/OpenSubsonic adapter](../server/subsonic.md) implements API-key authentication, public extension discovery, ID3 and logical legacy browsing/search, all ten album sorts, bounded original audio, optional FFmpeg MP3/AAC renditions, verified JPEG/PNG sidecars, private favourites/ratings/static playlists, persistent client queues and cached attributed rich information. Clients without native API-key fields can send a complete revocable key through legacy `u+p`; account passwords and salted-MD5 tokens remain unsupported. Submitted scrobbles retain only client-declared track/time evidence, alongside all-time counts; temporary now-playing reports remain private and expire without becoming history. Supersonic on macOS is the first real-client validation target, using legacy authentication, original audio and Title (A-Z); its request shape has been checked in official sources, but actual interoperability and target-device capacity still need validation. Unsupported routes/options fail explicitly; embedded artwork, bookmarks, index-based queues, conditional indexes and richer external information remain future work. The architectural priorities below still guide those additions.

Aède's own API (M2) is the contract, and it should be designed for Aède rather than for anyone else. Compatibility surfaces are then **translations on top of it**, never a second core — the moment a foreign API's model reaches into the catalog, that model has won.

**Subsonic / OpenSubsonic first, and it deserves higher priority than it sounds.** The original Subsonic API has been frozen since 2019 at version 1.16.1; OpenSubsonic is the community continuation, backwards-compatible in both directions and actively specified. Between them they are spoken by something like eighty clients — Symfonium, Supersonic, Feishin, Tempo, Amperfy and the rest — on every platform there is. Implementing it is the difference between "Aède has no mobile client" and "Aède has thirty", without writing an app. It is plausibly the highest return of any single item in this file.

## Converting files

Done, and described where the command is: see [Transcoding on the way out](../copying.md#transcoding-on-the-way-out).

The two decisions that mattered more than the feature both held. **ffmpeg is an external program, not a dependency** — invoked, detected, and its absence reported in a sentence; the dependency rule in `CLAUDE.md` was not bent. And **the converted files do not come back in through the front door**: `copy` refuses a destination inside a watched folder, so the originals stay the library.
