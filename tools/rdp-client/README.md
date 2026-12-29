# XenTerm RDP companion

Rune owns the window, tabs and framebuffer. Each RDP tab starts a dedicated
`xenterm-rdp` process from the directory of the running XenTerm binary.
The separate Cargo workspace lets IronRDP and the SSH client retain their
respective lockfiles. The main application's SSH dependencies are unchanged.

## Windows preview

From the repository root, run the following PowerShell command.

```powershell
.\scripts\build-rune-preview.ps1
```

Use `-Offline` once the dependencies of both workspaces are cached. The
optional `-RdpBuildDir` and `-RdpCargoHome` parameters separate build products
from downloaded crate sources. The script places both programs and notices in
`target\rune-preview\debug`. Run the main application with an explicit profile.
The helper has no interactive window or standalone account manager.

## Other targets

Build the main application with `remote-desktop` enabled and build the companion
with `cargo build --locked --manifest-path tools/rdp-client/Cargo.toml`. Ship
the two executables together in the same trusted installation directory. On
platforms using OpenSSL for native TLS the corresponding development headers are
needed. Only the Windows build has been compiled for this work.

## Boundaries

* The parent sends credentials through the child's inherited pipe only after a
  protocol version check. No credentials belong in command arguments or logs.
* The client requires NLA and validates the peer certificate against platform
  trust. A self-signed certificate must already be trusted for that host.
  The graphical-login fallback is disabled.
* The RDP helper exchanges screen updates and keyboard and pointer input.
  Clipboard, device, printer and drive redirection are not enabled.
* RDP sessions with a proxy or SSH jump chain are rejected by the current
  adapter. No direct fallback is attempted.
* A successful build or an offscreen screenshot does not verify authentication
  or connectivity to a remote Windows server.
