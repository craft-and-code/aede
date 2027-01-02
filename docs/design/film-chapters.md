# Film chapters

A concert film is one long track by default. An administrator can list one film by its chapters, which usually mark the songs. The film is only read. Build with `cargo build -p aede-cli --features experimental-ac3` to enable chapter discovery, playback and the administrator capability.

## Why it is a choice

Ratings, notes and playlists name a track by its file. Dividing a film replaces that track with several others, so dividing every film with chapters would detach statements nobody asked to move. The choice is therefore made for one film at a time and stored as its path in `split_films`, with the installation's shared data. Account backups do not contain it.

Nothing is deleted when a film is divided. Statements about the long track wait in the personal store, and find it again when the choice is taken back. The same applies to statements about chapters.

## Source identity

The physical `AudioFile` keeps the film's own reading, as an APE file does beside its [CUE tracks](data-images.md). Each chapter is a timed member with filesystem `matroska-chapters` or `mp4-chapters`, a `chapter-NNN` coordinate and its `start`/`end` in PCM frames. Before playback, the size of the film and the interval are compared with the film again.

Catalogue format 6 is written only while a film is divided. Other libraries keep their earlier format. Builds without `experimental-ac3` and earlier releases cannot load format 6. To return to one of those builds, turn off each split and scan with the feature enabled first. A Blu-ray or CUE catalogue then returns to format 5 or 4 respectively.

## Which films

- Matroska, MP4 or M4V, with AC-3 or E-AC-3 as the first supported sound track. Those frames describe and check themselves, so an interval deep inside a film opens without an index or decoding from the start. Other codecs are not offered.
- At least two chapters in the default edition. Hidden and disabled chapters are left out, and nested ones belong to their parent.
- Ordered editions are refused, because they can jump, repeat or open other files.
- In MP4, the text track that the picture or the sound refers to is read first. Nero's short list is used only without one. The edit list of that track is applied: some encoders shift it with the picture, and FFmpeg then reports a first chapter that starts before the film.

- An MP4 often carries stereo and surround versions of its sound. AC-3 plays only when nothing else does, and then its first track does, so the scan describes that track. For non-fragmented MP4, the demuxer sees only the selected sound. This prevents a shorter track such as subtitles from limiting seeks. Fragmented files keep the existing demuxer.

With `experimental-ac3` enabled, an `.m4v` file is scanned like an `.mp4` one, as a track of its own. It remains available as an album video.

## Boundaries

A chapter ends where the next one starts, even when the file declares an earlier end, and the first one starts with the film. Consecutive chapters therefore join without losing or repeating a sample. A mark in the last five seconds is a navigation point. The container rounds the length of the film, so up to one second may be missing from the last chapter; a longer gap is an error.

## Names

A chapter's name becomes the track title. “Chapter 01” and its equivalents say nothing, so those tracks are untitled and accept [entered names](../server/library-tools.md). The album is the film's album tag, or its file name; the title inside a film is used only for the numbered files of disc copying tools, because it often names whoever made the copy. Several divided films with one album name in one folder become its discs.

## Watching the film

The film is also an adjacent [album video](album-booklets.md). It stays in that list, marked `listed_as_tracks`, so that it can be watched. It must not follow its own chapters in album playback.

## Evidence

A generated film covers division, return, storage, exact joins and changed files. On a real concert of 2 h 32 min with 5.1 sound, all 22 chapters opened in less than 0.1 s, and seeks close to their ends left exactly the expected number of samples. A real concert in two M4V files gave its 22 named songs. They have a stereo track before the 5.1 one. Each song opened in less than 0.1 s and could be read to its exact end. Other multiplexers, E-AC-3 films, films whose only sound is AAC, Windows and Linux are not covered.
