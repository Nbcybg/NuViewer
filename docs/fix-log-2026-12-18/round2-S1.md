# Agent S1 — package.ps1: sign with a certificate on a token or in the cloud (thumbprint)

## What changed

### tools/package.ps1

- `tools/package.ps1:9-14` (comment at the top): signing is turned on with `NUVIEWER_SIGN_PFX` **or**
  `NUVIEWER_SIGN_THUMBPRINT` (a certificate in the Windows certificate store, where a USB token or SimplySign
  Desktop puts it), every program and the installer are verified after signing, and signtool and the
  certificate are checked before the build.
- `tools/package.ps1:15-20`: new parameter `-SignTool` (tests only): the signtool to use instead of looking one
  up on PATH / in the Windows SDK.
- `tools/package.ps1:23-134`: the signing code moved out of the `try` block into functions defined before the
  build:
  - `Find-SignTool` (27): the old PATH / Windows SDK lookup, now shared by the early check and signing.
  - `Get-SignThumbprint` (39): keeps the hex digits only (spaces and the invisible U+200E that a copy from the
    certificate dialog brings are dropped), upper-cases them, and stops with a clear message unless 40 hex
    digits remain.
  - `Find-SignCertificate` (49): finds the thumbprint in `Cert:\CurrentUser\My`, then `Cert:\LocalMachine\My`;
    checks the Code Signing EKU (1.3.6.1.5.5.7.3.3) and the expiry; the messages say what to do (plug the token
    in, log in to SimplySign Desktop). It remembers a machine-store certificate so signtool gets `/sm`:
    without it `/sha1` searches only the user store.
  - `Initialize-Signing` (74): reads both variables; stops when both are set ("set one of them"); converts and
    checks the thumbprint, or checks that the .pfx file exists; finds signtool. Returns whether signing is on.
  - `Invoke-SignTool` (96): runs signtool and returns its exit code (+ output when asked). It is the only place
    the password is passed to signtool; nothing prints it.
  - `Test-Signed` (109): `signtool verify /pa /v` must succeed and its output must have the timestamp line.
  - `Sign-Files` (121): signs each file (`/sha1 <thumbprint>` or `/f <pfx> /p <password>`, always
    `/fd SHA256 /tr <timestamp> /td SHA256`) and verifies it right after.
- `tools/package.ps1:136-138`: dot-sourced (only the tests do that), the script stops after the functions, so
  nothing is built or signed for real.
- `tools/package.ps1:145`: `$signing = Initialize-Signing` runs before the first cargo call.
- `tools/package.ps1:253`: "NOT code-signed" is printed only when neither variable is set (was
  `-not $env:NUVIEWER_SIGN_PFX`).

The order is unchanged: the 6 programs are signed before the installer is built (`:167`), the installer after
it was copied to dist (`:252`).

### docs/TRUST.md

- `docs/TRUST.md:87-90`: the "The programs are not code-signed" item still says nothing is signed today, and
  now says that `tools\package.ps1` signs and verifies with `NUVIEWER_SIGN_PFX` (a .pfx) or
  `NUVIEWER_SIGN_THUMBPRINT` (a certificate in the Windows store: token or SimplySign).

## How it was checked

No certificate and no real build.

- Parse check (Windows PowerShell 5.1 grammar):
  `[System.Management.Automation.Language.Parser]::ParseFile('tools\package.ps1', ...)` → **0 errors**.
- `powershell -NoProfile -ExecutionPolicy Bypass -File target\round2\S1tmp\test-signing.ps1`
  → **38 passed, 0 failed**.

The harness (`target\round2\S1tmp\test-signing.ps1`, outside the source tree) has a stub `signtool.cmd` that
writes its arguments to a log (`/p` replaced by `[redacted]`) and returns chosen exit codes, a stub
`cargo.cmd` first on PATH that records whether it was called, and a small fake repository so the whole script
runs end to end without a build. The certificate lookup is replaced in the function tests; the certificates in
the store were never used (the made-up thumbprints never match one).

Covered:

- none set: signing off, signtool not called, the full run finishes and prints "NOT code-signed".
- PFX set: `sign /f <pfx> /p [redacted] /fd SHA256 /tr <timestamp> /td SHA256 <file>`; the password is not in
  the log or the output; in the full run 7 files are signed and 7 verified (6 programs + installer), the
  installer included, no "NOT code-signed" line.
- thumbprint set: `sign /sha1 <thumbprint> /fd SHA256 /tr ... /td SHA256 <file>` with no `/f` or `/p`, then
  `verify /pa /v <file>`.
- both set: stops with "set one of them", cargo never starts (stub cargo log is empty).
- bad thumbprint (`xyz`): stops with the 40 hex digits message, cargo never starts.
- spaces in it: `AA BB …` with U+200E in front is normalized to `AABBCCDDEEFF00112233445566778899AABBCCDD`
  before the store lookup (the error names the normalized value), cargo never starts.
- unknown (made-up) thumbprint: stops with "no certificate with thumbprint …", cargo never starts.
- signtool failing to sign: stops ("signing … failed (exit code 1)"), verify not run.
- verify failing: stops ("verifying the signature … failed (exit code 1)").
- verify without a timestamp: stops ("signed but not timestamped").
- a certificate from the machine store gets `/sm` on the sign command.

## Not done

- No real signing (no certificate was used) and no real package build; the full runs used the stub cargo and
  stub signtool. No Rust code changed, so no cargo build/test was run.

# S2

Review of S1: two small defects in the signing functions.

## What changed

### tools/package.ps1

- `tools/package.ps1:107-112`: new `Hide-SignPassword`: when `NUVIEWER_SIGN_PASSWORD` is set, its value is
  replaced by `[redacted]` in a text. signtool's error text can quote the command line, which holds the password.
- `tools/package.ps1:114-126` (`Test-Signed`): the timestamp check (`:123`) accepts only a line that starts with
  `The signature is timestamped: `. The old pattern `timestamp(ed| verified)` also matched what signtool prints
  when there is **no** timestamp (`File is not timestamped.`, `SignTool Warning: File is not timestamped: <file>`)
  and the bad one (`The signature is timestamped, however the timestamp time is not valid.`), so those passed.
- `tools/package.ps1:136,138,140` (`Sign-Files`): the `sign` call is now made with `-Capture`, and a failure
  throws with signtool's own message, password replaced:
  `signing <file> failed (exit code <n>): <message>`. Before, the message went into the function's return value
  and the user saw only the exit code.

Only `tools/package.ps1` was changed (plus this log). The test script is outside the source tree, in
`target\round2\S2tmp`.

## How it was checked

No certificate, no real signing and no real build.

- Test script: `target\round2\S2tmp\test-signing.ps1`, the S1 script copied from `target\round2\S1tmp` (that
  file is left untouched) with the stub signtool changed to print the real signtool lines: `File is not
  timestamped.` and `SignTool Warning: File is not timestamped: <file>` when there is no timestamp,
  `The signature is timestamped, however the timestamp time is not valid.` for a bad one, and, when signing
  fails, an error that quotes the password.
- Against the old `package.ps1`
  (`powershell -NoProfile -ExecutionPolicy Bypass -File target\round2\S2tmp\test-signing.ps1`):
  **38 passed, 4 failed** - the 4 new checks: `missing timestamp stops the script`, `invalid timestamp stops
  the script`, `sign failure: signtool message in the error`, `sign failure: password in signtool output
  replaced`.
- After the fix, the same command: **42 passed, 0 failed** (the Windows PowerShell 5.1 parse check included).

## Not done

- No real signtool, no certificate and no package build: the tests use the stub signtool and stub cargo. No
  Rust code changed, so no cargo build/test was run.
