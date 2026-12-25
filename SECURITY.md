# Reporting a security issue

Use [GitHub private vulnerability reporting](https://github.com/syl20bnr/keywave/security/advisories/new) when available. If the form is unavailable, ask the [maintainer](https://github.com/syl20bnr) for a private contact channel in an issue without sharing any vulnerability details.

Include the affected Keywave versions, operating systems, whether the computers were paired, the steps to reproduce with synthetic data and the observed impact. Omit real keystrokes, clipboard contents, Discovery Keys, pairing codes and profile files. A profile contains the device's private identity.

## If a device or key is lost

Quit Keywave or pause sharing on the other computers. Forget the lost device on every computer that trusted it. If a Discovery Key was exposed, regenerate it on one remaining computer and transfer it privately to the others. Changing the Discovery Key alone leaves existing pairings intact.

If you suspect a download has been altered, stop using it and include its filename, release tag, source and SHA-256 digest in the report. See the [release guide](docs/releases.md#checksums) for checksum instructions.
