# aede-catalogue

A dependency-free library shared by Aède and Zénodote. It renders literal CSV cells and CRLF records, parses separators and recursively discovers JSON reports in a stable order. Identical canonical input paths are read once. An explicitly named report always requires validation, even when discovered earlier through a folder.

The applications retain their versioned document formats, size limits, identity evidence, conflict resolution and storage. See Aède's [catalogue export](../../docs/cli/export.md) and [analysis import](../../docs/cli/import.md). CSV preserves field contents. Treat untrusted spreadsheet values as text.
