# Updates come from a repository that holds only downloads

STFU updates itself, so its new versions have to be somewhere anyone can download them without signing in. We publish them to `SoraPlays1/stfu-downloads`, separate from the code. That was decided so the code could stay private, because a private repository would have needed a GitHub token inside the app, for everyone who has the `.exe` to find. The code has since been made public, but installed copies already look at the downloads repository, so it stays.

## Consequences

- Every installed copy looks at that address. Renaming or deleting the repository, or making it private, ends updates for all of them.
- Whoever can publish there can run a program on every Talker's PC. STFU checks each download against the fingerprint published with it, which catches damage but not a stolen GitHub account.
