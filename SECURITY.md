# Security policy

## Supported versions

mimop is in early development. Security fixes are made on `main` and
released in the next version; only the latest release receives fixes.

## Reporting a vulnerability

Please **do not** open a public issue for security problems. Report them
privately through GitHub's private vulnerability reporting:
<https://github.com/sksat/mimop/security/advisories/new>
(the "Report a vulnerability" button on the repository's Security tab).

Please include the mimop version or commit, how you ran it (CLI, web version,
or as a library), and a minimal firmware image or steps that reproduce the
problem. You should get an initial response within two weeks.

## Scope

mimop runs untrusted firmware by design, so these are in scope:

- Memory-safety bugs or unbounded resource use in the emulator or the CLI
  that firmware, an input file (ELF, UF2, Intel HEX, TOML
  fixtures) or a debugger client can trigger.
- The network servers the CLI can start (`--gdb`, `--bmp`). They bind to
  `127.0.0.1` only and expect a trusted local debugger; a way to reach them
  from another host, or to do more through them than debug the emulated
  target, is in scope.
- The browser client that `mimop serve` and `--web` start. It listens on
  `127.0.0.1` unless another address is given, and the printed URL contains an
  access token; a way to control it without that token is in scope.
- The web version at <https://mimop.dev>.

Inaccurate emulation of the target hardware, and panics or halts on
firmware the emulator does not model yet, are bugs rather than
vulnerabilities; please report them as normal issues.
