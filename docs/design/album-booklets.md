# Album PDF booklets

Aède discovers adjacent regular `.pdf` files whose filename contains `Digital Booklet`, ignoring case and accepting spaces, underscores or hyphens between the words. It does not inspect PDF prose, recursively traverse unrelated directories, modify documents or add filesystem paths to API responses.

Discovery covers the catalogued release folder and physical parent folders of its visible tracks, including multi-disc and image-backed tracks. Each candidate must remain within a current watched root and outside exclusions. Symbolic document links are refused. Listing is bounded to 64 album folders, 4,096 immediate entries per folder and 32 documents in total; an explicit read is bounded to 64 MiB and requires a PDF signature.

A document that disappears during discovery does not hide the other documents in its folder. Reading a known ID remains possible if extra booklets put the listing over 32 documents. Exact reads retain the folder, directory-entry, size and file-identity checks.

## API

The `album_booklets` status capability advertises:

- `GET /api/v1/booklets?ref=release:…`: `{ "release": "release:…", "items": [{ "id": "opaque-identity", "name": "Digital Booklet.pdf", "bytes": 123 }] }`.
- The same route with `&id=…`: original PDF bytes, `application/pdf`. The opaque identity binds path, size and precise modification time. On Unix it also binds the device, inode and status-change time, so restoring the modification time after an in-place edit still requires a fresh listing. It is not a client-supplied path or a durable catalog identifier. Modification times before 1970 are supported.

The listing and document GETs take their selectors from the URL and refuse request bodies. Ordinary read authentication, read-only accounts, supervised graph projection and no-store responses apply. Blocking file reads use the bounded inspection worker pool and a 20-second response timeout. Before publication, the handler reconfirms authorization, catalog publication/folders/roots/exclusions and the selected file's path/descriptor evidence. As with existing sidecar reads, pathname-based standard-library IO cannot eliminate every concurrent ancestor-directory race.

Phémios requests the capability/listing for the selected source/account. Missing capability hides the action on older engines. It renders one readable Digital Booklet/PDF label per document beside Album detail’s main Play action, with distinct filenames when several documents are available. Clicking downloads fresh authenticated bytes through a dedicated session-bound native command, validates the PDF again, publishes an account/source/content-scoped file in the disposable application cache and hands that path to the OS default viewer. The webview supplies only a release reference and opaque document ID. Logout, replacement sessions and clearing the cache retire pending operations before publication/opening. Local and remote libraries use the same route; browser-only use does not claim native system-viewer support.

No new dependency, database migration or automatic provider request is involved. Original documents are never moved or changed. A successful OS handoff does not certify that the chosen external reader rendered every page; other desktop platforms and installed-App behavior require native acceptance.

## Terminal album indicator

The CLI reuses `aede-core::booklets::AlbumSource` for human album/detail/discography/facet/edition views. A `📄` prefix indicates a discovered adjacent Digital Booklet PDF; `[PDF?]` preserves an unknown answer when the discovery budget is exceeded. Only displayed/paginated rows are inspected, without opening the document or changing the catalogue. JSON/CSV/M3U retain raw source titles. Adding or removing a booklet is reflected without rescanning. The server uses the same source snapshot and discovery, while retaining its own authorization/publication rechecks.

## Adjacent videos

An authenticated client can list clips from the exact selected release through `GET /api/v1/album-videos?ref=release:…`. The `album_video_formats_v1` capability enables the optional `formats=all` listing parameter. The default listing keeps MP4 and M4V for older clients. The wider list admits Matroska, WebM, AVI/DivX, QuickTime, MPEG program and transport streams, Ogg Video, ASF/WMV, FLV/F4V, 3GP/3G2, MXF, RealMedia, NUT and DV after checking the container header. A listed format identifies the container. Decoding depends on the client and codecs installed there.

A film whose [chapters are the edition’s tracks](film-chapters.md) stays in the list with `listed_as_tracks: true`. A client can offer it for watching, but should not add it to the album’s own playback, which would repeat the concert.

Each row provides its media type, original size, opaque identity and the duration when available from the MPEG-4 movie header. Clients may read the exact original with `id=…&encoding=binary` and a single byte range. Video GETs also refuse request bodies. Opening any range verifies the container even if the range starts after the header. Responses preserve the original media type and the server rechecks the selected release, access and file identity. Adding an adjacent video does not modify the source or require a library scan.

Video download IDs share the booklet's file identity rules. The separate selection key used by saved preferences and tag selection stays stable across an edit at the same path. Each listing applies its 32-candidate limit to the requested formats. Exact video reads and tag selections can still locate a known clip when the expanded listing exceeds that limit.
