# Exporting and importing saves as files

**Summary:** let the player keep a save outside the browser, and bring it back, so a web game's progress survives storage the browser clears or partitions.

## Motivation

On web, `/save/` lives in the origin's private file system and NVRAM in `localStorage`, and both belong to the browser. An embedded game, as on itch.io, is a third-party frame, so its storage is restricted ([web.md](../notes/web.md), "Saves"):

- Brave keeps it only briefly, so saves vanish soon after the player leaves the site.
- Chrome and Firefox partition it by the top-level site, so the embedded game and the same game opened directly have separate saves.
- Clearing site data, a private window, or a different browser or machine loses them too.

`navigator.storage.persist()` only guards against eviction when the disk fills, not against any of these. A file the player holds is the one copy no browser policy reaches.

## Proposal

- **Export:** packs the cart's `/save/` files, and optionally its NVRAM, into one file and offers it as a download, as frame capture already does on web ([loop.md](../design/loop.md), "Frame capture").
- **Import:** reads a file the player picks, checks it's an export of this cart, and replaces `/save/` and NVRAM with its contents. An export from another cart, or a damaged one, is refused with a clear error and changes nothing.
- **The cart triggers both,** from its own menu, since the browser only allows a download or a file picker after a user gesture. GEEB provides the operations, not the menu.
- **The format** holds the cart's identity, a format version, and each file's path and bytes, so an import knows what it's replacing.
- **Natively,** the same pair works against a file the player chooses, for moving saves between machines, though the save directory is already reachable there.

## Tasks

- [ ] The export format, and packing and unpacking it.
- [ ] Export on web, as a download, and natively, to a chosen file.
- [ ] Import on web, through a file picker, and natively, from a chosen file.
- [ ] Docs for carts: when to offer export, and why it matters for embedded web builds.

## Tests

- [ ] An export round-trips: export, clear storage, import, and every file and the NVRAM come back identical.
- [ ] An export from another cart, a truncated file and a file that isn't an export are each refused, with storage unchanged.

## Runs

- [ ] Export from an embedded build, import into the standalone one, in Chrome and Firefox.
- [ ] Brave with ephemeral storage on: progress kept across leaving and returning, through an export and import.
