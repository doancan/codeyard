# 0010: Terminal pictures are cells

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

Programs draw pictures in a terminal with Kitty's graphics protocol; Claude Code does so where it knows the terminal by name. The
emulator (`alacritty_terminal`) drops the commands and has no hook to say where a line went when it scrolls, wraps or is erased.

## Decision

- **A picture is tied to cells of the grid.** Claude Code prints placeholder characters (U+10EEEE) whose colour and combining
  characters say which part of which picture a cell shows. The grid moves, wraps and erases them like any text, so scrolling, the
  history limit, the alternate screen and clearing need no code. Drawing turns the cells in view into rectangles of a picture.
- **A picture placed at the cursor becomes such cells too.** Codeyard writes them itself, with another private character
  (U+10EEED) and the number of the placement as colour, and moves the cursor behind them as Kitty does. So there is one way to
  scroll, clear, select and draw a picture.
- **The commands are taken out before the parser** (`terminal_graphics.rs`), which would swallow them. Synchronized updates are held
  back before that (`terminal_output.rs`), so text, commands and answers keep their order.
- **No files.** The protocol lets a program name a file to draw. The program may run on another machine than the view thinks
  (`ssh` typed in a local terminal, `docker exec`), so a server could name a file here. Data comes in the output only, and
  every file gets the same answer.
- **Claude Code is told a capability, not a false name.** New shells get `CLAUDE_CODE_FORCE_TERMINAL_IMAGES=1`, which is documented
  for terminals that draw this way. `TERM`, `TERM_PROGRAM` and `KITTY_WINDOW_ID` do not pretend to be another terminal.
- **The program is not trusted.** Sizes are checked before memory is taken, decoding stops at the announced size and runs off the
  main thread, two at a time, and what is kept is bounded per terminal and for the app.

## Consequences

- Making a terminal narrower wraps a picture's rows like text; it is torn until the program draws again.
- A program may show a picture again long after its cells scrolled away (Claude Code's full-screen view does), and it does not send
  the data again. A picture placed in placeholders is therefore kept until the program deletes it, the terminal is reset or
  closed, or the limits need the room. It is not freed when its text leaves the history.
- Pictures are not saved. After a restart their cells are blank.
- No protocol change between the app and its agents: pictures are ordinary output.

- A picture placed at the cursor is replaced by text written over it, where Kitty would draw one over the other; `z`, offsets
  inside a cell and placements relative to another one are not carried out. The history is searched for its cells every ten
  seconds at most. When they are gone the picture goes too, unless the program gave it an id or a number: it can then ask for
  it again, and the limits decide.
- A picture is answered for before it is decoded, so that the answers keep their order. Data that turns out to be broken is an
  empty frame, and the program is not told.
- In the shell a big picture at the cursor gets fewer cells than it asked for (a preview, opened with a click), so that it does not
  push the text away. The cursor goes behind the cells that are drawn. A program that counts on its own size there is wrong by the
  difference; full-screen programs and those that keep the cursor (`C=1`) do count, so they get what they ask for.

## Alternatives

- **Remembering the line a picture is on**, as command marks do: a mark has one line, and rows that leave the history are counted
  and labelled for it (`terminal_rows.rs`). A picture has many, which are also overwritten, erased and moved one by one.
- **A changed emulator with pictures in it:** a fork to maintain.
- **iTerm2's images or Sixel:** every tool looked at can use Kitty's protocol too.
