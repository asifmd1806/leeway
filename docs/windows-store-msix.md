# Windows Store MSIX (candidate packaging scaffold)

The Microsoft Store can re-sign an MSIX package for free after certification. This does **not** sign Leeway's
existing GitHub MSI or EXE downloads or remove their SmartScreen warnings. The Store's MSI/EXE submission
route still requires a publisher signature chaining to a trusted certificate. See Microsoft's
[Windows code-signing options](https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options)
and [MSIX package requirements](https://learn.microsoft.com/windows/apps/publish/publish-your-app/msix/app-package-requirements).

Tauri v2 builds MSI and NSIS installers but does not natively build our Store MSIX. The scaffold is a
separate, manually invoked Windows SDK MakeAppx path, using the actual unbundled Tauri release application.
See [manual MSIX packaging](https://learn.microsoft.com/windows/msix/desktop/desktop-to-uwp-manual-conversion)
and the [Tauri CLI](https://v2.tauri.app/reference/cli/). The owner has supplied reserved product identity metadata, but previous Store submissions have not been checked. This creates a **candidate**, not a certified, signed or public Store package.

## Reserved product identity and candidate version

The owner provided the exact Partner Center product identity. It is recorded in
`apps/desktop/store/partner-center-identity.json` (public package metadata, no credentials).
The package Name is `NidhaAI.TryLeeway`, Publisher is
`CN=9CCB7C07-3382-4B98-8D5C-3D754C50BD72`, publisher label is NidhaAI and app display name is Leeway.
The expected PFN is `NidhaAI.TryLeeway_2w8mj2e8f783g`; Windows'
[PackageFamilyNameFromId](https://learn.microsoft.com/windows/win32/api/appmodel/nf-appmodel-packagefamilynamefromid)
must compute it from the Name and Publisher before a candidate is built. Package SID and Store ID are
recorded for later identity verification; neither is a signing credential or a manifest capability.

Build/test scripts live in the repository-level `scripts/windows-store/` directory; package-specific assets, identity and Tauri profile remain under `apps/desktop/store/`. The separate PR-only Windows candidate job uses the actual source app version in Tauri configuration and
a **diagnostic-only** four-component package version `1.<CI run number>.<attempt>.0`. This does not
assert a monotonic Store submission history. The bundle is explicitly not for submission, distribution or
installation. Before choosing a real Store package version, inspect previous Partner Center submissions
for this identity/architecture, choose a strictly higher value, and confirm the fourth component is zero
([Microsoft version rules](https://learn.microsoft.com/windows/apps/publish/publish-your-app/package-version-numbering)).
The existing Tauri identifier and ordinary release version track remain unchanged.

## Produce a local candidate

On a Windows 11 x64 build machine, install the normal Leeway prerequisites (MSVC, Node/npm, Rust targeting
`x86_64-pc-windows-msvc`, Tauri CLI v2 on PATH), Python 3, Git, and the Windows SDK (MakeAppx). The initial
candidate targets Windows 11 x64, rather than assuming older Windows has a compatible runtime. Use the supplied identity values from the JSON file and a **new, empty name** for the output directory. The manual command below still requires a separately confirmed app and Store version.

```powershell
python scripts/windows-store/build_msix.py `
  --package-name "NidhaAI.TryLeeway" `
  --publisher "CN=9CCB7C07-3382-4B98-8D5C-3D754C50BD72" `
  --publisher-display-name "NidhaAI" `
  --display-name "Leeway" `
  --app-version "<actual 3-part Leeway version>" `
  --package-version "<monotone 4-part Store version, ending in .0>" `
  --output "C:\LeewayBuilds\Store-Candidate-1" `
  --prepare-only
```

`--prepare-only` emits the escaped, typed manifest, properly sized logos derived from the existing Leeway
app icon, and Store-only Tauri config, without compiling or packing. It works on other platforms too.
After checking the exact identity and manifest, use a different output directory and omit
`--prepare-only` to build the candidate on Windows:

- The script uses a fresh Cargo target directory, builds the production UI with `npm ci` and `npm run build`,
  then calls Tauri `build --target x86_64-pc-windows-msvc --features store-msix --no-bundle` with the separate
  config override. It removes Tauri signing/update environment inputs. The Store config sets an empty updater
  key and endpoint list, disables updater artifacts, and the Store-only Cargo feature rejects updater commands
  even if a config changes accidentally. Normal builds do not enable this feature.
- The MSIX payload contains the unbundled `leeway-desktop.exe`, the app's manifest, and its own icon assets.
  Current Tauri config declares no package sidecars or extra resources; the front end is embedded. Validate
  actual built binary imports with e.g. Visual Studio's `dumpbin /dependents` on a clean Windows machine.
  Do not assume all required runtime DLLs are present simply because packaging succeeds.
- The script checks the binary's x64 PE header, invokes the x64 Windows SDK MakeAppx with validation enabled,
  checks the resulting archive and payload hashes, and creates an **unsigned** MSIX candidate. It never touches
  the normal installer build, GitHub updater, Linux/macOS distribution, keyrings, certificate stores, accounts,
  or Store publishing APIs.

The package uses `Windows.FullTrustApplication` and only the required `runFullTrust` restricted capability
because Leeway is a Win32 developer/agent workspace: user-authorized file/terminal/process tools, local
daemon, SSH and networking. That capability needs an honest rationale at submission. No speculative
restricted capabilities, installer custom actions, elevation request or external runtime bootstrapper are
included. This is not an AppContainer conversion; do not invent capabilities to circumvent Store review.
See [app capability declarations](https://learn.microsoft.com/windows/apps/package-and-deploy/app-capability-declarations).

## Runtime and certification gates (not yet satisfied)

Do not submit or distribute a candidate before these checks pass on an actual clean Windows VM:

- **Writable, persistent identity-scoped state.** Leeway's current `leeway_core::config::home()` falls back to
  relative `.leeway` when neither `LEEWAY_HOME` nor `HOME` exists; Windows GUI launches may not set `HOME`.
  MSIX packages install into protected WindowsApps, not a writable app directory. Plan a separate fix:
  preserve the explicit `LEEWAY_HOME` override, use an actual Windows user-profile path for unpackaged apps,
  and for packaged apps resolve package identity and a stable per-package LocalState directory (available to
  both GUI and daemon before Tauri setup). Test all state (sessions, bot/schedules, files, logs, provider
  credentials, daemon sockets/locks, browser profiles) for writes outside the installed package. Offer an
  explicit migration/import of existing unpackaged data with backup and verify credential access before
  switching; do not silently move, discard or merge user files. Test coexistence/uninstall isolation and
  whether to offer one-time migration guidance in the product.
- **Start at login.** Existing unpackaged behavior registers `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  against the current executable and defaults to on. That versioned executable location and automatic
  startup model aren't appropriate for MSIX. The explicit Store-only feature disables both raw Run registration
  and deletion, leaving any existing MSI/EXE registration undisturbed; it does not yet implement a
  user-consented packaged StartupTask. The settings choice may still appear but is ignored by this profile.
  Hide/label it unavailable or implement and test the appropriate packaged StartupTask before submission.
  Confirm daemon child launch, background runs, session restart handoff, shutdown and Store-managed update
  without relying on an old package path. Do not disable or rewrite the normal installer startup mechanism.
- **WebView2 and runtime dependencies.** Windows 11 has the Evergreen WebView2 runtime preinstalled, but test
  a clean/supported VM and a missing or disabled runtime failure; use an appropriate supported dependency
  strategy or direct users to official runtime support rather than injecting a bundled MSI/EXE bootstrapper.
  Verify the MSVC runtime, native GPU/media/audio components, all app startup modes, notification/tray,
  keyring, provider auth, SSH and terminal tools. See Microsoft's
  [WebView2 distribution guidance](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution).
- **Package identity, installation and updates.** Validate the actual unbundled Leeway executable and package
  with Windows SDK utilities and the Windows App Certification Kit; use a separate local development-signed
  copy (certificate subject matches the manifest Publisher and is trusted only on the test VM) for installing.
  The unsigned candidate itself is not a general sideload installer. Verify fresh installation, launch,
  two consecutive Store-profile version upgrades, uninstall, data retention policy, Store-managed updates
  (no GitHub Check for updates or updater download/install), and the ordinary MSI/EXE version's unchanged
  updater behavior. Replace provisional Windows version range with an actually tested range if necessary.
- **Review and policy.** Provide the owner's privacy policy, truthful listing, support contact, full-trust
  rationale, accurate disclosures for user-configured providers, plugins/workbenches, subprocess tools and
  remote hosts, and certification test instructions. Verify current Store policies for extension and
  downloaded tool/model behavior; do not assume a general-purpose agent passes certification.

Only after these gates pass and the owner explicitly approves submission, use Partner Center to submit the
MSIX. Microsoft signs the package after successful certification. No CA certificate need be bought for that
path; it does not sign standalone downloads. There is no Store upload workflow in this scaffold.

## Checks

From any machine, run `python scripts/windows-store/test_build_msix.py -v`. The tests verify exact escaped
identity, full-trust manifest, valid logo dimensions, versions and missing/unsafe inputs, Store updater
config isolation, and invalid binary rejection. The focused Windows CI check also compiles a disposable
tiny test executable and uses MakeAppx to validate an actual unsigned synthetic MSIX. The separate same-repository PR candidate job compiles the exact checked-out Leeway Store profile on Windows and stores only the unsigned MSIX and provenance/checksum as short-lived CI artifacts. It does not install, execute, sign, submit or publish Leeway, and therefore does not establish runtime or certification readiness.
