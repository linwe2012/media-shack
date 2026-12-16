# Quick hashes and exact evidence

A file matching its own recorded fingerprint is not a duplicate-index collision. The catalog can narrow candidates by size and a bounded quick hash. The exact duplicate scan reads whole files only to distinguish distinct physical files in a shared quick bucket, and can reuse valid exact results. Two names for one known physical file do not justify a full read. A quick collision is not an exact match.

Manual Replace quick-checks original and encoded output, then checks the staged encoded copy before changing the original. An ordinary original recorded with only the head/tail hash does not reread uncomparable extra windows when the user is keeping a backup. The sampled BLAKE3 path reads at most three 2 MiB windows per check (plus a bounded head/tail identity read); it does not record a fresh full digest. A cross-volume copy still transfers the file. Unverified moving-video coverage still requires the separate video verification step. An unchanged recorded quick fingerprint can proceed with a recoverable original. Missing or mismatched identity evidence requires explicit review. An explicitly selected permanent disposition on known local storage or a verified SMB share can use its ordinary confirmation when both saved quick fingerprints, non-aliased physical identities, size and modification time match. That confirmation discloses the bounded check. If file evidence changed, is not comparable, or either volume is unknown, the additional review identifies the uncertainty and offers Keep Backup; do not claim reliable historical change metadata on SMB.

Other mechanisms intentionally out of scope for the manual Replace speedup:

- Automatic cleanup and exact-duplicate cleanup retain the content/ownership checks governing which files may be removed.
- Revert and Organize undo journal exact content checks protect reversal or deletion of a recorded output.
- Encode, publication, and recovery paths may write exact attestations consumed by these guards. They are not duplicate collisions; change an attestation producer only together with its consumers and a reviewed replacement safety contract.
- A content digest is not moving-video coverage, and neither check substitutes for a controlled file identity or target-path check.
