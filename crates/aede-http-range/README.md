# aede-http-range

Select one bounded HTTP byte range for a known length. Aède keeps its unconditional fallback for If-Range on originals without a strong validator. Zénodote may supply a strong entity tag for verified bytes. Duplicate headers are errors. An invalid or unsatisfiable range returns `None` for HTTP 416. Applications handle authorization, HEAD, response headers, storage and transfer limits.
