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

GEEB is being built towards a single demo game, Blackout, which decides what comes first. Small, useful features can still go in along the way, but large ones wait until a game needs them.

## AI disclosure

GEEB makes use of AI-assisted development. I write and design the majority of the code, whilst the AI provides r&d support, larger portions of the web platform code, diagnostic code, demo and test carts, refactoring, unit tests, documentation, continuous integration and small parts I've requested here and there.

I have concerns about generative AIs and their usage in software projects. I'm compromising my position on them in this project to allow me to make genuine progress with this during my limited free-time. I plan to perform line-by-line reviews of new and changed code before every major release.

I suggest avoiding this project if this usage conflicts with your position on the subject.

## License

Licensed under either of

- Apache License, Version 2.0 ([license-apache.md](license-apache.md))
- MIT license ([license-mit.md](license-mit.md))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you,
as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.