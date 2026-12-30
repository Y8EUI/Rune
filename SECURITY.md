# Security

Please report a vulnerability privately: on this repository open **Security**, then **Report a vulnerability**. Say what you found, how to repeat it and which version you used.
Only the latest release gets fixes.

Download Rune only from [the releases page](https://github.com/LORDSL360/Rune/releases). GitHub shows the SHA-256 of each file there; compare it with `Get-FileHash .\Rune-Setup.exe`.
Updates come from the same page and count only with Rune's own signature (minisign, Ed25519) over the version, the size, the SHA-256 and the notes. The key is on no server: whoever takes over this repository still cannot send an update to anybody. A release without it is not shown, a changed setup does not run, an older version is refused, and nothing is installed unless you press Update. What this does not cover: the first download, and the owner's own PC with the key's password.
To check a setup yourself: `minisign -Vm Rune-Update.json -P <a line of crates/share/src/keys.txt>`, then compare the SHA-256 in it.
The captions engine and models are downloaded from this repository only after you agree, and their SHA-256 is checked before use.
