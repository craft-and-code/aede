# aede-terminal

Aède and Zénodote use `read_password` for confirmed masked terminal entry and explicit single-line redirected input. The limit follows `aede-accounts`. Prompts go to stderr. Read the password before taking a writer lock. The caller must discard input on any error, including terminal restoration failure.

Aède playback uses the same scoped Unix terminal mode and Windows console guard. Portable tests exercise key events, error handling and restoration.
