# Verifying a download

Sotto is **not signed with a publisher certificate** yet: no Authenticode certificate on Windows, no Apple Developer ID on macOS. Both systems therefore warn about the download, and the warning is honest — the operating system genuinely cannot tell who built the file.

What exists instead is verification you can perform yourself. It answers a narrower question than a publisher signature — "is this the file the release workflow produced?" rather than "who is the publisher?" — but it is the part that catches a tampered mirror or a corrupted download.

## Checksums

Every release carries `SHA256SUMS.txt`, generated from the draft release's own assets by the release workflow. Download it next to the installer and check:

```bash
# macOS
shasum -a 256 --ignore-missing -c SHA256SUMS.txt

# Linux
sha256sum --ignore-missing -c SHA256SUMS.txt
```

```powershell
# Windows PowerShell — compare against the line for your file
# (or 'Sotto-vX.Y.Z-windows-x64-portable.zip' for the portable ZIP)
$file = 'Sotto-vX.Y.Z-windows-x64-setup.exe'
Get-FileHash ".\$file" -Algorithm SHA256
Select-String -Path .\SHA256SUMS.txt -SimpleMatch $file
```

Replace `X.Y.Z` with the version you downloaded. A checksum published in the same place as the file protects against an accidentally corrupted download and against a mirror that serves something else. It does not protect against someone who can rewrite the release itself — for that, see the update signature below.

## Update signature (minisign)

Update artifacts are signed with a minisign key whose public half is compiled into the app (`plugins.updater.pubkey` in `tauri.conf.json`) and reproduced here:

```text
untrusted comment: minisign public key: A9C6A58CB5E59739
RWQ5l+W1jKXGqdNMnGRzgTdrAGl9xu+fRs0CSQnQb+h5MMb1B2pvOfKj
```

Installed Windows and macOS builds verify this signature before applying an update. The Linux packages and portable Windows ZIP are manual downloads. Use [checksums](#checksums) for those files. Linux shell commands below can verify a Windows or macOS update artifact on a Linux host.

To check a downloaded artifact by hand, download the update artifact and its matching `.sig` file.

For Windows, download the main Windows installer and extract its matching `Sotto-vX.Y.Z-windows-x64-setup.exe.sig` from `Sotto-<tag>-windows-x64-fallback.zip`. The same ZIP contains the fallback installer and its signature. For macOS, use the `.app.tar.gz` update archive and the matching signature from the release.

Tauri wraps the minisign signature in Base64. Decode it first, then pass the decoded file explicitly to [minisign](https://jedisct1.github.io/minisign/):

```bash
artifact='Sotto-vX.Y.Z-windows-x64-setup.exe' # replace with your downloaded asset name

# macOS
base64 -D < "$artifact.sig" > "$artifact.minisig"
# Linux: use this command instead of the macOS command above
# base64 -d < "$artifact.sig" > "$artifact.minisig"

minisign -Vm "$artifact" -x "$artifact.minisig" \
  -P 'RWQ5l+W1jKXGqdNMnGRzgTdrAGl9xu+fRs0CSQnQb+h5MMb1B2pvOfKj'
```

```powershell
# Windows PowerShell, with minisign installed
$artifact = 'Sotto-vX.Y.Z-windows-x64-setup.exe' # replace with your downloaded asset name
[IO.File]::WriteAllBytes("$artifact.minisig", [Convert]::FromBase64String((Get-Content -Raw "$artifact.sig")))
minisign -Vm $artifact -x "$artifact.minisig" `
  -P 'RWQ5l+W1jKXGqdNMnGRzgTdrAGl9xu+fRs0CSQnQb+h5MMb1B2pvOfKj'
```

The key above is worth exactly as much as the channel you read it over: if this page could be rewritten, so could the key printed on it. It is most useful when you compare it against the copy you already have — inside an app you installed earlier, or in the repository history.

## Opening an unsigned build

**Windows.** SmartScreen shows "Windows protected your PC" for an unknown publisher. To continue: **More info** → **Run anyway**. The warning is reputation-based, so it fades as more people install the same signed-by-nobody build, and it returns whenever the file changes.

**macOS.** Gatekeeper refuses the app because it is neither signed with a Developer ID nor notarized. After dragging Sotto to Applications:

1. Open it once — macOS refuses and offers only **Done**.
2. **System Settings** → **Privacy & Security**, scroll to the message about Sotto being blocked, and press **Open Anyway**.
3. Confirm in the dialog that follows.

The right-click → **Open** shortcut still works on older macOS versions; on current ones the Privacy & Security route is the reliable one.

Both of these are the operating system doing its job. They will stop appearing only when the builds are signed — see the code-signing checklist in [Release process](RELEASE.md).
