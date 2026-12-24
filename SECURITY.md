# Security

## Reporting a vulnerability

Please do not describe a vulnerability in a public issue. If the [Security tab](https://github.com/Ognisty321/fs-editor/security) shows **Report a vulnerability**, use that. If it does not, open an issue that says only that you have a security problem to report, and you will get a private way to send the details.

Say which version it is, what an attacker can do, and how to reproduce it. A sample file helps.

Fixes go into the next release. Older versions are not patched, so check with the [latest one](https://github.com/Ognisty321/fs-editor/releases/latest) first.

## What counts

Opening a file should never run code or write outside the places the editor uses. A subtitle, video, font, session, timecodes, keyframes or dictionary file that crashes the editor in a way that could be exploited, or that gets around the questions below, is a vulnerability.

## Scripts are programs

These run with your permissions, by design:

- **Macros** (`.lua`, `.moon`) in the automation folders, or loaded by you. When a subtitle file lists scripts of its own, the editor asks before it loads them, and the default answer is "No".
- **AviSynth and VapourSynth scripts** (`.avs`, `.vpy`).

What a script does after you allowed it is not a vulnerability in FS Editor. Run only scripts from people you trust.

## Network

The editor contacts the network by itself only for the daily update check, which is off until you turn it on. **Help → Check for updates** asks GitHub when you choose it, and **Help → Help** opens the user guide in your browser. Macros may use the network: DependencyControl downloads modules.
