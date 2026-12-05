# P1 proof of life — real Drive calls, real bytes

Captured on the build host (Linux aarch64, no display) against the account's own
Drive, using the client credentials at `~/.config/osdrive/google.json`
(GCP project `cloudflare-personal`, Drive API verified enabled).

## 1. Listing root

```
$ osdrive list --token-file ~/.config/osdrive/google.json
100 items in root [Google Drive — fitra.fep@gmail.com]
KIND           SIZE  NAME                                  ID
dir               -  Classroom                             0B3zN5ErgGeUoflJoYVRPUkVXZVZYUC1sRWtUdmtnSFY5RzBqbTRQVWNmZ3E1LTdnV3d3aHM
dir               -  Colab Notebooks                       1pdv6eI-wJCr25EUHS-duQl7yllt0yZm-
dir               -  english_books                         1rjHDFkfeVrYXeS7HA-3FzRHexFiGh_Y3
dir               -  Essays                                1z8NurOmYTOdeH6fYJG3M45EgtIbe1QXs
dir               -  Gemini Gems                           1bSuZJstSFbYTXZzwrRLaQHjLmlNWGkRx
dir               -  GoodNotes                             1G9gJDyxhnd_SuPHMVr2hhqjKbpMmtabc
```

## 2. Listing a folder

```
$ osdrive list 1rjHDFkfeVrYXeS7HA-3FzRHexFiGh_Y3 --token-file ~/.config/osdrive/google.json
10 items in 1rjHDFkfeVrYXeS7HA-3FzRHexFiGh_Y3 [Google Drive — fitra.fep@gmail.com]
KIND           SIZE  NAME                                  ID
file        1317290  NEW-30-DAYS-TRICK.pdf                 1DKjCmPUZEUI2f8geBgsV9ENAJB5IoRde
file        1048721  NEW-AMAZING-PHRASAL-VERB-...pdf       1K-sf9lGAodLdTrh-DEoRbVDE4BVmvlfM
```

## 3. Download, byte-exact

```
$ osdrive download 1DKjCmPUZEUI2f8geBgsV9ENAJB5IoRde /tmp/p1-proof.pdf --token-file ~/.config/osdrive/google.json
downloaded NEW-30-DAYS-TRICK.pdf -> /tmp/p1-proof.pdf (1317290 bytes)

$ ls -l /tmp/p1-proof.pdf
-rw-rw-r-- 1 ubuntu ubuntu 1317290 Dec  5 03:19 /tmp/p1-proof.pdf

$ file /tmp/p1-proof.pdf
/tmp/p1-proof.pdf: PDF document, version 1.5, 54 page(s)
```

The size matches Drive's reported `size` exactly and the bytes are a valid PDF —
so the normalised `RemoteFile` mapping, the OAuth refresh, the Drive client and the
streaming download all work against the real API, not a fixture.

## 4. Headless safety

```
$ osdrive --version
osdrive 0.2.1

$ osdrive --gui          # on a box with no Wayland/X11
osdrive: could not open a window: neither DISPLAY nor WAYLAND_DISPLAY is set. …
osdrive: a Wayland/X11 session with a Vulkan driver is required for the GUI.   # exit 1, no panic
```

## Reproduce

```bash
# any machine with a browser for the first login
osdrive auth login --client-secret ./client_secret.json
osdrive list
osdrive download <FILE_ID> ./out.bin
```
