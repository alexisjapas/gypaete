# ADR-0063: A tab is a page, which holds one terminal or several, and a new tab opens a page of its own

- Status: Proposed
- Date: 2026-12-25
- Refines: [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md)

**In short.** Each tab of the strip is a page. A page holds one terminal, or
several that share it. Whatever opens a terminal opens a new page, unless it
was asked for beside the one that has the keys. Going to another page and
coming back finds each page as it was. Terminals are put together by dragging
a tab onto an edge, and taken apart by dragging a terminal by its bar back to
the strip.

## Context

On 2026-12-25 the owner said, of a window where several terminals share the
screen: "imagine I am on the one in the bottom right corner and I open a new
tab with anything in it: it goes to that place too. I want it to open a whole
new page, and to be able to drag things." They decided that much. They left
the rest to this record: how it is done in the best tools, what is dragged
where, and what each key does.

### What the window does today

This was read in the code that day.

- A place, one working tree, has at most one arrangement (`layouts` in
  `workspace.rs`, the tree of `split.rs`).
- Every way of showing a tab goes through one function: a click on the tab,
  Ctrl+Tab, a notification, the list of what waits, a merge, or a tab that
  was just opened. When an arrangement exists and the tab is not in it, the
  tab takes the place of the terminal that had the keys. That decision is in
  ADR-0024: "A tab that is selected while it is not on the screen takes the
  place of the one that had the keys."
- So the arrangement holds a number of terminals, whichever they are, and
  every tab that is opened or looked at changes it. "Show alone" in the menu
  of a tab is the only way back, and it removes the arrangement.
- Ctrl+Tab goes through the terminals of the arrangement when there is one,
  and through all the tabs otherwise.
- The order of the tabs is the order the sessions were created in, and
  nothing changes it.
- A tab dropped in the middle of a terminal takes its place, and the
  terminal that was there leaves the screen.

```text
Today, 1. Three tabs share the screen. C, at the bottom right, has the keys.

  fix-login   [● A Claude] [● B Claude] [○ C shell]  +
 ┌──────────────────────┬──────────────────────┐
 │ A                    │ B                    │
 │                      │                      │
 │                      ├──────────────────────┤
 │                      │ C             ◀ keys │
 │                      │                      │
 └──────────────────────┴──────────────────────┘

Today, 2. Ctrl+Shift+T opens D. It goes where C was, and C leaves the screen.

  fix-login   [● A Claude] [● B Claude] [○ C shell] [○ D shell]  +
 ┌──────────────────────┬──────────────────────┐
 │ A                    │ B                    │
 │                      │                      │
 │                      ├──────────────────────┤
 │                      │ D (new)       ◀ keys │
 │                      │                      │
 └──────────────────────┴──────────────────────┘

Today, 3. A click on C puts C back, where D is. Nothing gives back the screen
of step 1 to D alone: "Show alone" on D removes the arrangement.
```

In these drawings `●` is an agent at work, `?` an agent that waits for you,
and `○` a terminal at rest.

### How other tools do it

The documentation of these tools was read on 2026-12-25. Some default keys
were read in their source, which is marked *source*. There are two families.

**A tab holds panes**: tmux, WezTerm, Windows Terminal, Zellij, Kitty,
Ghostty, Terminator, Konsole, Tilix, iTerm2, Warp, and browsers with a split
view.

- **New tab.** In every one of them a new tab is a page of its own, and
  splitting is another command.
- **Splitting by keys.** Ghostty on Linux (*source*) uses Ctrl+Shift+O for
  the right and Ctrl+Shift+E for below. Warp uses Ctrl+Shift+D for the right
  and Ctrl+Shift+E for below
  ([Warp](https://docs.warp.dev/terminal/windows/split-panes)). Windows
  Terminal uses Alt+Shift+Plus and Alt+Shift+Minus
  ([Windows Terminal](https://learn.microsoft.com/en-us/windows/terminal/panes)).
- **Moving to a neighbour.** Ctrl+Shift+arrows in WezTerm
  ([default keys](https://wezterm.org/config/default-keys.html)) and Konsole
  (*source*). Ctrl+Alt+arrows in Ghostty (*source*) and Warp. Alt+arrows in
  Windows Terminal, Terminator and Tilix.
- **Closing.** The key closes the pane that has the keys, and the tab with
  its last pane, in Windows Terminal ("If you only have one pane,
  Ctrl+Shift+W will close the tab"), tmux, Terminator, Tilix and Kitty.
  Closing a whole tab is a key of its own (Ghostty `close_tab`: "Close the
  current tab and all splits within it"; iTerm2 "Close All Panes in Tab").
  WezTerm is the exception: its Ctrl+Shift+W closes the tab and asks first.
- **Ctrl+Tab.** It goes through tabs, not panes, in WezTerm, Windows
  Terminal, Ghostty and Warp. Tilix goes through the terminals of a session,
  and Warp has a setting for panes too.
- **Dragging.** Kitty documents almost the whole of what is proposed below
  ([overview](https://sw.kovidgoyal.net/kitty/overview/)):
  - "hover over another tab for 0.6 seconds to switch to it, then keep
    dragging into its content area to choose a split position";
  - a tab "can also be dropped into the content area of another tab to
    insert its window at the highlighted edge". The drop always goes to an
    edge;
  - "The outer 10% at either end of a tab, the gaps between tabs and the
    ends of the tab bar show an insertion marker instead. Dropping a window
    there puts it into a new tab at that position."
- **Taking a pane out.** Warp: "Drag the Pane to the tab bar to move it
  into another Tab, or make it into a Tab", by its header. Orca: "drag its
  icon or center grip onto that tab"
  ([Orca](https://orca.dev/docs/model/tabs-panes-splits)). Terminator drags
  a terminal by its title bar, and switches to the tab under the pointer
  ([Terminator](https://gnome-terminator.readthedocs.io/en/latest/gettingstarted.html)).
  By command: tmux `break-pane` and `join-pane`, and Zellij `BreakPane`.
- **Browsers.** Chrome makes a split view by dragging a tab to an edge of
  the page, and undoes it with "Separate split view"
  ([Chrome](https://support.google.com/chrome/answer/16971124)). Edge shows
  "two websites per tab", and "Separate two tabs" keeps both
  ([Edge](https://explore.microsoft.com/en-us/edge/features/split-screen)).
- **What the tab of a page says.** The title of the pane that is active
  (WezTerm's example, iTerm2). Kitty puts a bell on a tab "if a window in
  the tab that does not have focus has a bell". Zellij puts a mark "next to
  the tab's name" for a pane that needs you
  ([Zellij](https://zellij.dev/documentation/inbox.html)). Warp's vertical
  tabs give "each split pane ... its own row", with a badge when it is
  "waiting for user approval"
  ([Warp](https://docs.warp.dev/terminal/windows/vertical-tabs/)).
- **Narrow windows.** Kitty's dividers "stop when an adjacent region reaches
  its minimum size". Orca: "Resizing the window doesn't shuffle your
  layout". Nothing more was found.

**Panes each have their own tabs**: VS Code, Zed, JetBrains, and two tools
for agents, cmux and Orca.

- Each group has a strip of its own. What is opened goes into the group
  that has the keys. VS Code: "When you open another file, the editor that
  is active will display the content of that file"
  ([VS Code](https://code.visualstudio.com/docs/getstarted/userinterface)).
- cmux: a surface is "a tab within a pane. Each pane has its own tab bar"
  ([cmux](https://cmux.com/docs/concepts)).
- That is exactly what the owner does not want: the new tab lands at the
  bottom right, in the group that has the keys.

## Decision

### A tab is a page

- A place holds pages, in an order. A page is one tab of the strip. It holds
  one terminal, or several that share its room, in rows and columns as
  today. Each terminal is still one session of the daemon.
- **What is opened gets a page of its own**, at the end of the strip. That
  is true of Ctrl+Shift+T, the `+`, a task, `gypaete new`, the "Reviewer" of
  ADR-0058, and what the daemon starts for a proposal. The window shows it
  when the window opened it, as today.
- **Showing a terminal shows its page, as it was.** A click on a tab, a
  notification, the list of what waits, a merge: each shows the page that
  holds that terminal and gives it the keys. Nothing that shows a terminal
  changes a page. A page remembers which of its terminals had the keys.

```text
Proposed, 1. The same three, on one page. Its tab has a mark for each of them.

  fix-login   [● ● ○  C shell]  +
 ┌──────────────────────┬──────────────────────┐
 │ ● A  Claude       ⠿  │ ● B  Claude       ⠿  │  ◀ the bar of each one:
 │                      │                      │    its mark, its name, and
 │                      ├──────────────────────┤    ⠿ to hold it by
 │                      │ ○ C  shell        ⠿  │
 │                      │               ◀ keys │
 └──────────────────────┴──────────────────────┘

Proposed, 2. Ctrl+Shift+T opens D on a page of its own, which is shown.

  fix-login   [● ● ○  C shell]  [○ D shell]  +
 ┌─────────────────────────────────────────────┐
 │ D (new)                              ◀ keys │
 │                                             │
 │                                             │
 └─────────────────────────────────────────────┘

Proposed, 3. A click on the first tab: A, B and C are back as they were,
and C has the keys again.
```

### What the tab of a page says

- A page with one terminal has the tab of today.
- A page with several shows the mark of each terminal, in the order they are
  on the page (left to right, then top to bottom). Then comes the name of
  the terminal that has the keys there, and the colour of its agent.
- When one of them waits, the tab is drawn as the tab of a waiting agent is
  today, wherever that agent is on the page.

```text
  [● ? ○  C shell]     B waits for you: its mark says it, and the tab is
                       drawn as waiting although C has the keys.
```

### Together

- **Onto the page that is shown.** A tab dragged onto an edge of a terminal
  goes on that side, as today. If that tab is a page of several, they all
  come, as they were. Each terminal has four edges, one per side, and **the
  middle of a terminal is not a place**: the nearest edge is shown and taken,
  as in Kitty. Today's "in its place" goes: it sent the terminal that was
  there off the screen.
- **Onto a page that is not shown.** Hold the tab still over the tab of that
  page. After 0.6 seconds that page opens, and the drag goes on there.
  Released on the middle of a tab, without waiting, the terminal joins that
  page beside the terminal that has the keys there: at its right if that
  terminal is wider than it is tall, below it otherwise.

```text
Drag the tab of D onto the right edge of A. While it is over it, the half it
would take is shown.

  fix-login   [● ● ○  C shell]  [○ D shell]  +
                                     │ dragged
 ┌───────────┬──────────┬────────────▼─────────┐
 │ A         │░░░ D ░░░░│ B                    │
 │           │░░░░░░░░░░│                      │
 │           │░░░░░░░░░░├──────────────────────┤
 │           │░░░░░░░░░░│ C                    │
 └───────────┴──────────┴──────────────────────┘

D is shown and the three are not. Hold the tab of D over the first tab: after
a moment it opens, and D is dropped there on an edge.

  fix-login   [● ● ○  C shell]  [○ D shell]  +
                    ▲ held here
```

### Apart

- **Each terminal of a page of several has a bar** above it: its mark, its
  name, and `⠿` to hold it by. A page with one terminal has no bar: its tab
  is what holds it.
- **Dragged by its bar onto an edge** of another terminal of the page, it
  moves there.
- **Dragged into the strip**, a line shows where it would go between two
  tabs. Dropped there, it is a page of its own at that place, and the others
  take its room.
- **Dragged over a tab**, it goes to that page, as a tab does.
- **The menu of its bar** says "Move to a page of its own", which takes the
  place of "Show alone", and "Close".
- **A tab dragged in the strip** goes where it is dropped. That is how pages
  are put in another order.

```text
Drag B by its bar into the strip, after the first tab: B is a page of its
own there, and A and C share the room.

  fix-login   [● ○  C shell] ▏[● B Claude]  [○ D shell]  +
 ┌──────────────────────┬──────────────────────┐
 │ ● A  Claude       ⠿  │ ○ C  shell        ⠿  │
 │                      │               ◀ keys │
 │                      │                      │
 └──────────────────────┴──────────────────────┘
```

### Keys

| Keys | What they do |
|---|---|
| Ctrl+Shift+T | Opens a terminal on a page of its own (as today) |
| Ctrl+Shift+O | Opens a terminal at the right of the one that has the keys, on its page |
| Ctrl+Shift+E | Opens a terminal below the one that has the keys, on its page |
| Ctrl+Shift+arrows | Give the keys to the terminal on that side, on the page |
| Ctrl+Tab, Ctrl+Shift+Tab | The next page, the one before. Pages only, not the terminals of a page |
| Ctrl+Shift+W | Closes the terminal that has the keys, and asks first when its program runs. The others take its room. The last one closes the page |

- Ctrl+Shift+O and Ctrl+Shift+E are Ghostty's keys on Linux, and Warp has
  Ctrl+Shift+E for below too. Ctrl+Shift+D, Warp's key for the right, is
  already the one that shows the changes here.
- Ctrl+Shift+arrows are those of WezTerm and Konsole. Alt with the arrows is
  left to the programs.
- **Closing a whole page** is in the menu of its tab: "Close page". It asks
  first, and names what still runs there, since closing ends each program.

### Narrow windows

- A page keeps its arrangement, whatever the size of the window.
- When one of its terminals would have fewer than 20 columns or 5 rows, the
  page shows only the terminal that has the keys, with the bars of all of
  them in one row above it. A click on a bar shows that terminal instead.
- The arrangement comes back as soon as there is room again.

```text
  fix-login   [● ● ○  C]  [○ D]  +
 ┌──────────────────────────┐
 │ ● A ⠿ │ ● B ⠿ │ ○ C ⠿    │  ◀ the bars, in one row
 ├──────────────────────────┤
 │ C                 ◀ keys │
 └──────────────────────────┘
```

### What is kept

- The pages of each place, their order, and which terminal of each had the
  keys are kept in `window.json`, as the arrangement is today. They are
  view state: no other client hears of them.
- **Reading a `window.json` from before.** The one arrangement of a place
  becomes one page, at the place of its first terminal in the order of
  creation. Each other tab is a page of its own, in that order.
- A session that no page holds gets a page of its own at the end: one that
  was started while no window was open, for instance.

## Consequences

- Opening, or being led to an agent by a notification, no longer undoes an
  arrangement. A place can have as many arrangements as it has pages.
- An agent that waits on a page of several is still seen in the strip, by
  its mark and the colour of the tab. Its name is not: the tab names the
  terminal that has the keys.
- Each terminal of a page of several loses a line of room to its bar: about
  22 pixels, the height of one line of text and a half.
- The window keeps an order of the tabs of its own, instead of the order of
  creation. A second window, or another computer, sees its own order.
- What was "in its place" is gone. Exchanging two terminals is two drags.
- Ctrl+Tab no longer goes through the terminals of a split screen: that is
  Ctrl+Shift+arrows now.
- Three new keys are taken from the programs: Ctrl+Shift+O, Ctrl+Shift+E and
  Ctrl+Shift+arrows. A program that reads them does not get them.
- More to build and test than the minimal fix below: pages in the model of
  the window, drops in the strip, holding still over a tab, the bars, the
  narrow mode, and reading the old `window.json`.

## Alternatives considered

- **Panes that each have their own tabs**, as VS Code, Zed, JetBrains, cmux
  and Orca do. Every terminal always has a tab, so nothing needs a bar. But
  there is a strip above each group, and a new tab goes into the group that
  has the keys. That is the bottom right corner the owner complained about.
  Not chosen.

```text
Alternative. Each group has its strip. Ctrl+Shift+T opens D in the group of
C, at the bottom right: the arrangement stays, but D lands where the keys
were.

  fix-login
 ┌──────────────────────┬──────────────────────┐
 │ [● A Claude]      +  │ [● B Claude]      +  │
 │ A                    │ B                    │
 │                      ├──────────────────────┤
 │                      │ [○ C] [○ D shell] +  │
 │                      │ D (new)       ◀ keys │
 └──────────────────────┴──────────────────────┘
```

- **Keep one arrangement per place, and show every other tab alone.** It is
  the least to build: a tab that is not in the arrangement is shown alone
  instead of taking a place in it, and clicking a tab of the arrangement
  brings it back. The strip stays as it is. But there is only one
  arrangement per place, its terminals are still one tab each, which have
  to be marked as going together, and taking one out still needs something
  to drag. Not chosen, because a page does all of it with one idea.
- **Ctrl+Tab through the terminals too, page after page.** Every terminal is
  one key away. But the key would no longer follow what the strip shows, and
  only Tilix and an option of Warp do it.
- **The middle of a terminal exchanges the two.** The dropped one takes the
  place, and the one that was there goes where the dragged one came from.
  Nothing is lost, but a large middle zone makes a drop that was meant for
  an edge do something else. Kitty has no middle.
- **The tab of a page of several names all its terminals.** Everything is
  said. But the names are cut at once in a tab 210 pixels wide, and the
  marks already say which one is waiting.
- **A key to take a terminal out of its page.** tmux has one (`!`). The menu
  of its bar does it here, and moving a terminal is rare enough that a menu
  is enough to begin with.

## References

- [ADR-0024](0024-the-window-shows-worktrees-with-tabs.md), which
  this refines: tabs, and how they share the screen.
- [ADR-0058](0058-an-agent-that-did-not-write-a-change-reviews-it.md), the
  "Reviewer" tab.
- [Kitty, overview](https://sw.kovidgoyal.net/kitty/overview/), for dragging
  between tabs.
- [Warp, split panes](https://docs.warp.dev/terminal/windows/split-panes)
  and [vertical tabs](https://docs.warp.dev/terminal/windows/vertical-tabs/).
- [Windows Terminal, panes](https://learn.microsoft.com/en-us/windows/terminal/panes).
- [WezTerm, default keys](https://wezterm.org/config/default-keys.html).
- [Ghostty, keybind reference](https://ghostty.org/docs/config/keybind/reference).
- [Orca, tabs, panes and splits](https://orca.dev/docs/model/tabs-panes-splits).
- [VS Code, user interface](https://code.visualstudio.com/docs/getstarted/userinterface).
- [cmux, concepts](https://cmux.com/docs/concepts).
- [Zellij, inbox](https://zellij.dev/documentation/inbox.html).
- [Chrome, split view](https://support.google.com/chrome/answer/16971124).
