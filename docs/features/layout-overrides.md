# Layout overrides: a cart's own keyboard and mouse layout

**Summary:** let a cart replace GEEB's default keyboard and mouse layout with its own.

## Motivation

GEEB's default layout is one-handed and the same with or without a mouse ([input.md](../design/input.md), "Keyboard and mouse"). Some games want something else: a different hand position, the wheel bound to something, or keys moved for a genre's conventions. The default is already a list of bindings, so an override is a list the cart supplies instead.

## Proposal

- A cart can replace the whole keyboard and mouse layout. Pad mappings aren't overridable; they come from gilrs's SDL database.
- Bindings are ordered lists. Duplicate sources are dropped with a warning, and the first binding for a target is the one prompts show.
- Reserved keys get a warning: Esc, Ctrl, Alt, Super and Print (reasons in input.md).
- Scrolling is bound with a momentary binding, so each event is a tap. It isn't in the default layout.
- Player rebinding, once it exists, sits on top: the player's binding, then the cart's, then GEEB's default.

## Tasks

- [ ] The cart-facing way to supply a layout.
- [ ] The duplicate and reserved-key warnings.

## Tests

- [ ] An override replaces the keyboard and mouse bindings and leaves the pads alone.
- [ ] A duplicate source is dropped with a warning.
- [ ] A reserved key gets a warning.
