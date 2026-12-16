# Rescan, content and locations

These are product rules, not a claim that the current database fully implements the model.

- A job follows the content it was created for. A location is a distinct path to that content. A verified move retires the old live path and records the new one; a copy adds another location, even when its bytes match exactly. Keep history, including verification and saved output references.
- A rescan may retire an absent location when its scanned scope and reachable original device establish that it is gone. Deleting a folder retires its missing descendants. A disconnected drive or share, unreadable scope, or canceled scan is not proof of deletion. Keep those associations and say which scope could not be checked. A saved root may remain configured after its current results become empty.
- A content match alone does not choose a target for **Replace** or disposal. When multiple live paths match, ask which exact path to replace. Leave every other copy untouched unless the user explicitly selects it for a separate disposal action. Verify the selected path and identity again before writing.
- Keep staged output references and completed result history available for recovery. Rescan must not operate on or delete user files.

The current queue schema still stores source and destination paths on jobs. A future migration could make the content/location relationship explicit; that migration and its ambiguity and recovery policy are not part of this fix.
