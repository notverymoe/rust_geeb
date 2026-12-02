# GEEB

**Good Enough Engine Basics**: a small, code-only game framework for Rust, in the spirit of LÖVE (Love2D).

> **Status:** early development. Nothing here is usable yet.

GEEB provides windowing, input, rendering, audio and asset loading. You write the game loop and the game itself.
GEEB has no ECS, scene graph or editor, and it doesn't own your game objects.

It targets small projects, somewhere between fantasy consoles and PS1-era games, with 2D and low-poly 3D treated as equals.

## Platforms

- Linux
- Web (WebGPU only)
- Windows is designed for, but untested until I have a Windows machine.
- Android is planned, but not yet supported.

GEEB is being built towards a single demo game, Blackout, and features it doesn't need wait.

## AI disclosure

GEEB's runtime engine code is written by hand, apart from small pieces I've asked for. AI assistance is limited to:

- answering questions and giving design advice
- reviewing code
- writing unit tests
- drafting and maintaining the documentation in `docs/`, under my direction
- writing the diagnostic and timing carts, which are test tools rather than part of the engine

The original build and CI configuration in the initial commit were drafted with AI assistance.

`CLAUDE.md` is the brief the assistant works from, and `docs/` holds the design and plans.
Both are kept in the repository so the assistant's role is visible.

I have ethical concerns about the use of AI, such as the lack of explicit consent and
credit for training data, its effect on both the technical and creative aspects of a
project, the unpredictability of its outputs, the environmental impact of its creation
and use, and my use of it contributing to the perception of wider adoption. I do feel like
I've had to compromise here, in order to make use of the free time I have for development.

## License

Licensed under either of

- Apache License, Version 2.0 ([license-apache.md](license-apache.md))
- MIT license ([license-mit.md](license-mit.md))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.