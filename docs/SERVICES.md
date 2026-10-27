# Desktop runner and startup before login

Opening Llama Deck does not install a service or ask for administrator approval.
The desktop manages its bundled llama.cpp process as your normal user. Start,
Stop, tray controls and **Start runner with app** all work in this mode without
administrator access. Closing into the tray keeps inference running; **Quit
Llama Deck** stops the runner and exits.

**Runner before login** is optional and off by default. Stop the runner before
changing this switch. Turning it on explicitly installs and enables the native
OS service, using the operating system's authorization dialog. Installation
leaves inference stopped. Subsequent Start/Stop actions control that same service
without administrator approval; the desktop never starts a second engine.

**Stop** only stops inference and its service process. It retains the installed
service, its permissions and the Windows virtual-account profile for the next
Start. Removing those resources belongs to disabling before-login startup or
explicitly uninstalling the service, not to ordinary Start/Stop.

| Platform | Before-login service | Runner identity | Runtime control |
| --- | --- | --- | --- |
| Linux | systemd | Your normal user | Scoped PolicyKit permissions and a private Unix socket |
| macOS | launchd system daemon | Your normal user | Owner-only activation and private control sockets |
| Windows | Service Control Manager | Dedicated passwordless virtual service account | Scoped service DACL and authenticated local named pipe |

While before-login startup is on, the other desktop startup switches are on and
locked. The app saves your previous choices. Turning the switch off removes the
system service and its app-created integration, restores those desktop choices,
and returns Start/Stop to the normal desktop runner. Ordinary settings saves
cannot change this mode or discard its saved choices. Unrelated unsaved settings
remain available to save or cancel separately.

The **Danger zone** also removes an installed system service, including an unused
installation from an older version. The runner must be stopped first. Neither
removal path deletes models, downloaded files, settings, credentials or source.
Cancelling OS authorization retains the previous mode. An ambiguous operation
blocks Start until its result is reconciled, avoiding two competing runners.

## Removal scope

- Linux removes its managed systemd unit, enablement links, PolicyKit rule and
  action, fixed boot helper, account-specific installation lock and unused
  integration directories. Its user-side installer and released IPC files are
  removed too. Other users' units and unknown files are preserved.
- macOS removes its LaunchDaemon, activation socket, protected service logs and
  installation lock, user boot markers, installer and verified staged runtime
  files. It only removes empty directories and known generated cache files;
  unknown contents, symlinks and model weights are preserved.
- Windows records the exact access rights it adds, before changing a folder's
  permissions. Removal reverses those additions on every recorded path,
  including model folders no longer in the library. Existing permissions and
  subsequent unrelated changes are retained. It removes its SCM registration,
  journal and temporary files. A generated virtual-account profile is passed to
  Windows' profile-removal API only after its identity, location and disposable
  contents are verified. Unknown profile contents or selected model/data paths
  are retained with an explicit warning so they cannot be silently erased.

Windows may keep a generated profile file in use after the service and its
permissions have been removed. That native removal remains committed: the app
restores desktop mode and shows the remaining cleanup in Settings. Restart
Windows normally if requested, then retry cleanup from the Danger zone. Opening
the app does not silently request elevation or reinstall the removed service.
The cleanup record remains until the profile's files and OS references are
confirmed gone. Unfamiliar profile data is retained for review.

Old Windows installations without a journal can only recover known app/model
paths. Their app-specific service SID identifies explicit grants to remove;
permissions of other identities and inherited rights are untouched. A path
removed from an old configuration before journaling cannot be reconstructed.

Startup before login needs persistent executable/resource paths and access to
model folders. Linux requires systemd and PolicyKit for this optional feature;
normal inference does not. Temporary AppImage mounts cannot host a persistent
boot service. macOS stages only a verified executable and bundled runtime copy
outside Desktop/Documents privacy restrictions, retaining at most two versions.
Model folders still follow OS permissions. Windows encrypted personal files and
mapped network drives can be unavailable to its service account. Encrypted system
disks must be unlocked before a service can use them.

For source development, stop the runner before rebuilding. Reopen the rebuilt
app and press Start. No separate service command is required. Desktop login
startup needs a stable native build; a Vite-dependent development executable is
not registered as a login app.
