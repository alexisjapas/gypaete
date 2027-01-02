# Status

What exists today, and how far each part was tried. Gypaete is pre-alpha: it is
in development, and what it does changes from one day to the next. The
milestones are those of the [roadmap](roadmap.md); how to use what is there is in
the [user guide](guide.md).

| Feature | Milestone | Status |
|---|---|---|
| Cargo workspace, Nix flake, CI, GPUI terminal prototype | 0 | Done |
| Daemon, session host processes, attach and detach, CLI | 1 | Used every day |
| Agent status for Claude Code, shown in the window and in the list of sessions, with desktop notifications | 2 | Used every day |
| Repositories, a worktree and a branch per task, setup scripts; tasks started from the window | 2 | Used every day |
| Adding a repository, finding one that was moved, opening and removing a worktree from the window | 2 | Implemented, tried in tests only |
| The window arranged by working tree, with tabs in each (agents and terminals), dragged beside or above one another; a worktree made under a name that is proposed; agents found on the machine and chosen in the window | 2 | Implemented, tried in tests only, with stand-ins for the agents |
| Each tab a page of one terminal or several (ADR-0063): a new tab on a page of its own, pages left as they were, terminals put together by a tab, taken apart by their bar, the keys that open a terminal beside another and go to the next one, a page with too little room, the arrangement of before read as one page | 3 | Implemented, tried in window tests and in a test of what is read of `window.json`, with shells; not yet by hand |
| Replacing the daemon without ending a session; a client says when the daemon is another build, when its own build was replaced, and which sessions run in a host of another build | 2 | Implemented, tried from the command line |
| Sessions that come back after everything was stopped, or after a restart of the machine: listed as stopped, and started again by a click, with what their terminals showed | 2 | Implemented, tried without a real restart of the machine and with a stand-in for the agent |
| An agent without its terminal (ADR-0072): its conversation drawn by the window, what it asks answered there, and the way to its terminal and back | 7 | On trial, and the default since 2027-01-02, for Claude Code only. Tried in window tests with a stand-in, and with the real Claude Code 2.1.358 and its smallest model on one computer: in a window off screen, one request that changed a file and ran commands once allowed; through the daemon with a throwaway client, commands refused, questions, a turn stopped, a sub-agent, both ways between the page and the terminal, and a daemon that restarts. Not yet by hand, not between two computers, not for hours, nor with a login that expires |
| The conversation with the agent of the main working tree beside the page of its project, which writes topics and commits them alone | 7 | On trial, for Claude Code only. Tried in window tests with a stand-in for the agent. What it is told to commit was tried once with the real Claude Code and its smallest model, from a command line, in a repository made for that: it wrote one topic and committed it alone, beside another change that was staged. The page itself was not tried yet with the real Claude Code |
| Codex as a second agent: its status, and its conversation taken up again | 2 | Implemented, tried with the real Codex against a stand-in for its model |
| An agent says that its worktree is ready to be merged, checked against git and shown in the window and in the list of worktrees | 3 | Implemented; Claude Code 2.1.347 did its part some twenty times on 2026-12-25, on a throwaway repository |
| What is left in the worktrees of agents started without Gypaete: those that are finished in one line, removed together after one question, and work that was left unfinished taken up by an agent | 3 | Implemented, tried in tests only: real repositories, a program of somebody else, and a stand-in for the agent. Who is at work is read from `/proc`, on Linux only: elsewhere nothing of this is told |
| Merging a worktree that is ready from the window, on the word of its agent, and removing it with its tabs | 3 | Implemented, tried in tests; a first worktree was merged with it on 2026-12-23, and others on 2026-12-25 through the client protocol, as the window asks, on a throwaway repository |
| Several worktrees that are ready, merged one after the other | 3 | Implemented for Claude Code: the agents of those that fell behind and conflict are asked, one at a time, to take the merge in; one without a conflict stays ready and is tested with the main branch when merged. Tried on 2026-12-25 with Claude Code 2.1.347, on a throwaway repository, with main moved by hand |
| Several worktrees that go together, tested as one with `.gypaete/check` and merged at once; an agent repairs when the tests fail | 3 | Implemented for Claude Code. Tried on 2026-12-25 through the client protocol, on a throwaway repository: sets of two and three, a repair by Claude Code 2.1.347, main moved by hand and the daemon restarted or stopped while the check ran, work left uncommitted in a worktree or in the main working tree |
| Those that conflict in such a set merged next by themselves, once their agents resolved it within the bounds of ADR-0056 and the check passes | 3 | Implemented for Claude Code. Tried on 2026-12-25 with Claude Code 2.1.347 through the client protocol, on a throwaway repository: two rounds, main moved by hand, an agent interrupted, one closed, the daemon restarted while an agent resolved or before it was asked, and a check that failed for a set of one |
| Whose way the merge of a worktree that is ready is in: nobody's, or the worktrees at work that would conflict, from what they committed | 3 | Implemented, tried in tests only |
| The work of a worktree that is ready reviewed by a second Claude Code that did not write it, its blocking points sent back to the author for three reviews at most, said on the line and in the question of the merge, notified once it is over, turned off per repository (the first step of ADR-0058) | 3 | Implemented for Claude Code as author. Tried in tests, and once on 2026-12-25 with Claude Code 2.1.347 on a throwaway repository of two files: the reviewer found a test missing, the author added it, and the second review found nothing blocking, in 14 seconds. The window and the notification are tried in tests only. Not yet tried on this repository |
| How the author of a reviewed worktree resolved its conflicts with the main branch, reviewed on its own, sent back once at most, and waited for by a set that goes by itself (ADR-0058) | 3 | Implemented for Claude Code. Tried in tests only, with stand-ins for the author and the reviewer |
| Auto-mode: topics started in batches that share no file, reviewed, tested, merged without the user and cleaned up, one batch or batch after batch (ADR-0070) | 3 | Implemented for Claude Code, on one computer. Tried once, on 2027-01-01, through the client protocol on a throwaway repository of four small scripts, with Claude Code 2.1.358 on Haiku 5.5: three topics in two batches, one conflict in Markdown taken in by its agent, one review that asked for a correction. The rest in tests only, with stand-ins for the agents: a check that fails and its repair, a topic that waits for the user, a daemon that is replaced, and what the window shows. Not tried: more than two agents at a time, a real project, the limit of the subscription |
| What an agent repaired in a merge together, reviewed before the user is asked, its blocking points sent back to that agent for three reviews at most, and merged without the user reading it when nothing blocks (ADR-0058) | 3 | Implemented for Claude Code. Tried in tests only, with stand-ins for both agents |
| A note, for each worktree that is merged, of whether it would have gone without the user, by the rule that ADR-0058 tries without following it | 3 | Implemented. Tried in tests only. A merge of one worktree with "Merge" is noted, but nothing says so in the window |
| "Merge" kept from the line and the bar above the tabs while a reviewer reads, "Being reviewed" in its place; "Merge without waiting for the review" and "Merge once reviewed", which merges by itself through the check once the review ends well (ADR-0064) | 3 | Implemented, tried in tests only: in the window with a stand-in for Claude Code, and in the daemon with a check that passes. Not yet tried with a real reviewer |
| A worktree whose agent waits for an answer said to be "ready, but waits for your answer", left out of what is merged without the user, and merged on purpose after a question that says it first (ADR-0068) | 3 | Implemented, tried in tests only |
| The review in words of a worktree that is ready, beside its terminal, named "Review" with a dot until seen: what it does for the user, what to look at in gold, what is good to know, each with who says it (Gypaete, the second agent, or its author in italics); a point or a request sent to its author, and a merge from there; the card of `gypaete ready` and the areas of `.gypaete/areas` (the first step of ADR-0059) | 3 | Implemented, tried in tests only. Not yet tried with a real agent writing its card |
| The pictures of the window on that page: drawn by Gypaete with `.gypaete/pictures` as soon as a worktree is ready, before on main and after in the worktree, at the lowest priority, and compared to the pixel; not drawn again when nothing `.gypaete/pictures-from` names changed | 3 | Implemented, tried in tests, and once on 2026-12-25 on a copy of this repository with a daemon of its own: 3 min 41 s for main and 3 min 43 s for the worktree, each built from nothing with the cache of sccache, 214 MB for each set of 249 pictures, a build directory of 3.9 GB for the folder of main; 4 scenes of 249 changed, where the heading that was renamed is. The compilations that go through the shared sccache server run at its priority, not at the lowest. Not yet tried on worktrees that are merged here |
| A request that is off topic handed over to the agent that is on its subject, or proposed as a session in its worktree or in a new one | 3 | Implemented; Claude Code did its part in a few tries, on a throwaway repository. That it is told of a proposal the user dismissed, with or without a reason, is tried in tests only, with stand-ins. That a proposal stays through a restart of the daemon and while its session is stopped, was tried with a stand-in for the agent, from the command line. That one of a closed session is shown in the main working tree and started from there is tried in a window test. That the window shows one on the tab of a stopped session, and starts it from there, was not tried. That one is shown in the terminal of its agent alone when several share the screen, in a narrow or low one too, and that its tab says so while that terminal is not on the screen, is tried in a window test |
| One agent for each topic: a proposal for a topic that somebody is on is refused, and one that waits goes away when an agent comes on its topic | 3 | Implemented, tried in tests only, with stand-ins for the agents. Two computers were tried as two daemons on one. No real agent was seen to decide what becomes of a request that is refused. That an agent at work is told something after the step it is at was tried in tests with stand-ins; that Claude Code stops cleanly when asked was seen in two tries, one without its screen and one in its terminal |
| What agents ask, the documents to accept and the points to follow, in one panel by project, kept on disk; the answers given to the agent as a message | 3 | Implemented for Claude Code, tried in tests; the real one asked, and went on with the answer, in a few tries on a throwaway repository |
| An explanation an agent writes with `gypaete tell`, read on a sheet beside its terminal, selected and copied | 3 | Implemented for Claude Code, tried in tests; the command was run by hand in a session, not yet by the real agent |
| A word in the window when a second agent is opened in a folder where one runs | 3 | Implemented, tried in tests only |
| Repositories where nothing is active folded to their name in the list, and unfolded by a click on the arrow before it | 3 | Implemented, tried in tests only |
| The page of a project, opened by a click on its name: what was committed lately, what waits, who works where, the branches and the README; and `gypaete project` for the same in a terminal (ADR-0065) | 3 | Implemented, tried in tests only: with real repositories, stand-ins for the agents, and a second daemon for the other computer. Not yet by hand |
| The page of all projects: what waits for the user in any of them, and a line for each with its agents, its topics and its last days (ADR-0065) | - | Implemented, tried in tests only: up to fifteen made-up repositories, stand-ins for the agents, and a second daemon for the other computer. Not yet by hand |
| What the user has to decide, in one place: the questions of agents, the `Decide` lines of topics and the records still proposed, each once, on the page of all projects and on that of each; and an answer given to the agent on the topic, or to one started for it | - | Implemented, tried in tests only: made-up repositories and stand-ins for the agents. No real agent was seen to write such a line, nor to write an answer down. Two computers were tried as two daemons on one. Not yet by hand |
| What is used of the subscription of Claude Code, in a bar under the terminal | 3 | Implemented; the real Claude Code 2.1.347 reported it to a daemon once, and the bar was tried in tests only |
| The changes of a worktree, file by file, opened before it is merged | 3 | Implemented, tried in tests only |
| Comments on the lines of these changes, sent to an agent of the worktree at once | 3 | Implemented for Claude Code, tried in tests; the real one took such a message whole |
| Push, pull and fetch from the window, and how far a branch is from its remote | 3 | Implemented, tried in tests only |
| Commit from the window of what is not committed in a working tree, all of it, with a message of the user, refused while an agent there is not at rest | 3 | Implemented, tried in tests only |
| What should not leave the computer (passwords, keys, addresses, home directories, words of the user) looked for with Betterleaks before a merge or a push, and shown in the question, which goes on anyway; `.gypaete/scan` in its place; turned off per repository or in all | - | Implemented, tried in tests only: with stand-ins, and with the real Betterleaks 1.10.1 on a made-up repository. Its rules were run by hand on the whole histories of four real repositories, of 91 to 478 commits: 3, 2, 0 and 0 things told, of which the first 3 are false, in 0.7 to 2.1 seconds each. Not yet by hand in the window |
| The topics of a project (ADR-0066): a small file each in `.gypaete/topics`, read, checked and changed by `gypaete topic`, without the daemon; told to the agents that start in a repository that has some | - | Implemented. Tried in tests, on a throwaway repository by hand, and to write the topics of this repository. No real agent was seen to keep them up to date yet |
| What the user has to try of a topic in trial, on the page of its project: "It works" or what is wrong, kept by the window and given all at once to an agent | - | Implemented, tried in tests only, with stand-ins for the agents. No real agent was seen to write what there is to try, nor to take what was found. Not yet by hand |
| The topics on the page of a project: a graph by theme with what each lacks, a board by stage, the topic that is looked at, an agent started on it, and what each agent is doing as it happens (ADR-0066, ADR-0067) | - | Implemented, tried in tests only: real repositories, stand-ins for the agents, and pictures with the topics of this repository and those of another. The words of what is done come from Claude Code only. Not yet by hand, nor with another computer |
| Agents started on several topics at once, from the page of a project, with the model and the effort chosen for all of them; those that should merge without a conflict ticked first (ADR-0070) | - | Implemented, tried in tests only, with a stand-in for the agents. Not yet by hand, nor with a real agent |
| What is set up in a project, on its page: eighteen lines found without the network, each settled by an agent, by Gypaete in a worktree, or put aside; and files of `.gypaete/` kept on this computer only | - | Implemented, tried in tests: real repositories, stand-ins for the agents and for `gh`, `cargo audit`, `cargo deny`, `npm` and `pnpm`. What is found was read by hand on four real repositories. The look at the history was tried with a script and with the real Betterleaks, on made-up repositories. No real `gh` made a repository, and no real look for faults was started from there. Not yet by hand in the window, nor with another computer |
| A new version marked with a tag, from the page or the menu of a project, and sent when asked; what starts for it is read in `.github/workflows` | - | Implemented, tried in tests only, with a folder as the other side. Not yet by hand |
| Two computers of one user: `gypaete-link`, pairing in a terminal by six digits shown on both, forgetting a computer, accepting turned off, and `gypaete --computer <name>` | 4 | Implemented without the window; tried in tests and by hand with two computers on one, on the loopback interface, and between two computers of the owner |
| The other computer in the window: one connection to each, a repository of both shown once, its worktrees labelled with its name and grayed while it does not answer, the arrow beside the "+", what waits there in the panel, and whether this computer is open and to how many it is connected | 4 | Implemented, tried in tests only, with a second daemon and a stand-in for the link |
| The computer chosen wherever the window starts an agent: a topic, several, auto-mode, a proposal, a worktree, a task, a tab; what the chosen one lacks said first | 4 | Implemented, tried in tests only, with a second daemon and stand-ins for the link and the agent. Not between two computers |
| Computers reached from other networks through the public relays or one of the user's own, off until the user says yes, and whether each is reached directly or through a relay (ADR-0068, ADR-0069) | 4 | Implemented; tried in tests with relays on one computer, and by hand through the public European relay between two simulated networks of one computer. Not between two real homes, on a mobile network or across a sleep |
| The version and the commit of each program, of each paired computer on the page "Computers" and in `gypaete computer list`, one that is behind or ahead said in words, and what an older one cannot do; `scripts/compatibility`, which tries the programs of an earlier version against those of the checkout | 4 | Implemented, tried in tests and between programs of two commits on one computer. No version is tagged yet |
| The page "Computers", opened by the indicator: this computer open, closed or offline, a computer disconnected and connected again, pairing with a click on a computer of the local network whose page is shown too, or by a line of text, forgetting a computer after a question, a link of another build said and restarted | 4 | Implemented; tried with two links on one computer, in a window test and by hand, not between two computers. What was not tried is said below |
| Main branches of two computers that follow each other by git over the link, and "Join" when they parted | 4 | Implemented; tried in tests with two links and two daemons on one computer, not between two computers |
| The icon of the notification area counts and tells for every paired computer | 4 | Implemented; tried in tests, and by hand with two links on one computer, not between two computers |
| An application for Android, paired by a code it reads: what waits on every computer, the conversations of agents without their terminal, with what they ask, questions answered, terminals with the keys a phone lacks, and the merge of what was reviewed (ADR-0070) | 4 | Implemented. Its Rust core is tried in tests, with a real link and daemon, and a relay on the same computer. The application was tried by hand on an emulator with Android 16, with a stand-in for the agent: pairing by the camera and by the line, a permission, a prompt, a question, a merge, both themes; and for a conversation, its steps, a command and a long file to allow, a plan, questions, a refusal in words, a message taken back, a turn that is stopped. Not on a real phone, on a mobile network or through a public relay, nor with a real agent. No notifications |
| GitHub pull requests, where a repository chose them: opened from the window, followed on the line with their checks, logs and comments, a failure told to the agent by itself and its correction pushed, a comment sent on request, merged by GitHub | 6 | Implemented. Tried in tests, of the daemon and of the window, with a stand-in for `gh`; reading was tried once with `gh` 2.108.0 on a public repository. Opening, pushing to and merging a pull request on GitHub itself were not tried |
| macOS, push notifications, Windows, structured (ACP) mode, minimal editor, plugins | 7 | Planned |

## How far it was tried

Gypaete has been exercised on NixOS under Wayland only.
The X11 backend is compiled in but has not been tried.

- **By automated tests:** the daemon killed under running sessions, with real
  processes; and, driving a real window off screen: colors and text styles, wide
  and combining characters, box drawing, typing, control keys, scrollback with
  the wheel and with Shift+PageUp and Shift+PageDown, the zoom of the whole
  window by its keys and by the wheel with Ctrl, and the grid its program is
  told of then, paste, selection, copies
  requested by the program (OSC 52), the mouse events a program asks for: wheel,
  clicks and drags, and the focus gained and lost, for a program that asks to be
  told.
- **The status of agents** was tried with Claude Code 2.1.347 in one short
  session, and with Codex 0.177.4 against a stand-in for its model. OpenCode and
  Mistral Vibe were not tried.
- **Worktrees** were tried on a throwaway repository.
- **Sessions that come back** were tried with the processes told to terminate as
  a machine that shuts down tells them, not with a real restart, and with a
  stand-in for Claude Code, not with the real one.
- **The icon of the notification area** is tested on a session bus of its own, and
  was seen in one panel only, that of COSMIC, before its last changes.
- **The link to the other computers** was tried with two or three
  "computers" on one, each with directories of its own and a link on a port
  of 127.0.0.1: pairing, refusing the code on either side, a line with
  another secret, the two minutes that pass, an unknown key, a computer
  forgotten while it is connected, accepting turned off, a key that others
  can read and a list that others can change, in tests; and by hand,
  `gypaete --computer` listing, starting, attaching to, typing in and closing
  a session of the other, and stopping and replacing its daemon. The owner
  tried it on 2026-12-25 between two computers of theirs on one network,
  both on NixOS with UDP port 7393 open: pairing, listing, starting,
  attaching to and typing in a session of the other, accepting turned off,
  and a computer forgotten while attached to one of its sessions. Whether
  mDNS alone finds the other was not looked at apart.
- **The relays** are those of iroh run by the tests on 127.0.0.1, and two
  "computers" that share no address, one with IPv4 only and one with IPv6
  only: each reaches the other at its own relay; nothing is contacted before
  the user said so, nor closed, nor offline, nor after a "no"; a relay that
  stops is left for the next one, and taken again once it is back; a computer
  that went to another relay is found by the list it told; a direct path is
  taken when there is one, before a relay and after; a stranger who comes
  through the relay is sent nothing, in 200 attempts, and does not end a pairing
  that waits; a computer that was just paired, or is listed while it dials, is
  let in; two that are paired again are, though the relay is the faster way; a relay
  that lets in and hangs up at once is left, and gone back to once it works,
  however long that took. That only the DNS of the system
  is asked, and that iroh does not follow what is announced on the local
  network, was looked at in a network namespace. By hand on 2026-12-31, with throwaway keys and
  the public European relay, two links in network namespaces, each behind a
  NAT of its own: paired on one network, one moved to the other, was reached
  at once, and again 5 s after a cut of 40 s. Both NAT were simulated: that
  two computers behind real ones come to a direct path was not seen. A relay
  of the user's own with a certificate was not tried, only its place in the
  list. A Gypaete without relays pairs and works with this one, in both
  directions, on one network.
- **The size of a session shown by several windows** was tried in window tests
  only, with a second client on the same daemon in the place of the other
  computer: a larger one and a smaller one, taken back by a key, by what is
  pasted, by a click, by the tab and by the window that has the focus again,
  and left alone by a window without its user. Not between two computers.
- **The compression of what crosses the link** was tried with two links and two
  daemons on one computer: a real Claude Code that was recorded, and a link of
  the build before on either side, with which nothing is compressed. Not
  between two computers.
- **The voice** (`gypaete voice`) was tried with a synthetic French voice only,
  through the real `pw-record` and a sound system of its own whose microphone
  was a file: four sentences with words of code, the six models of the list
  downloaded with it, on the processor of a desktop computer (Ryzen 7 7800X3D)
  and on its graphics card (RTX 5070 Ti). Everyday French was written without
  a fault by the three that were given such a sentence; `worktree`, `commit`
  or `crate` were not always, and Qwen3, which was told these words, did best.
  On that processor a sentence of 9 seconds took from 0.2 to 0.5 s with those
  of Cohere and Parakeet, and 1.1 s with Qwen3. On the card the first sentences took up
  to 5 s, and the next 0.1 to 0.3. Not tried: `arecord`.
  The program the window runs was tried on a laptop (Ryzen 9 5900HS, RTX 3050)
  with Cohere Transcribe 2 Nano alone, on one such sentence of 5 seconds without a
  word of code, from a stand-in for `pw-record`: loaded in 1 to 2 s while one
  speaks, it wrote it in 1 s on the processor, and in 0.1 to 0.3 s on the card, with
  one wrong word there. The window was tried in window tests, with a stand-in for
  that program. Not tried: a real voice, a real microphone, the key on a real desktop.
- **What the voice is worth in French with words of code** was measured on
  2027-01-02, on a laptop (Ryzen 9 5900HS, RTX 3050), with synthetic voices
  again: the 24 sentences of `gypaete voice keep` in two voices of Piper, which
  say the English words as a French speaker does, and 60 of the 298
  French-English sentences of the benchmark CoSE-E. Wrong words in 100:

  | | Words of code | French and English mixed |
  |---|---|---|
  | Cohere Transcribe 2 | 5.2 | 5.8 |
  | Cohere Transcribe 2 Nano | 8.1 | 6.4, the language found |
  | Parakeet Ultra, told 46 words | 8.2, and 9.3 without | 6.6, without |
  | Qwen3-ASR 1.7B, told 46 words | 5.1, and 10.4 on 46 sentences without | 17 on 33 of them: it translates, and spells numbers out |

  The words told were those of the sentences; with 205 of which most were not
  said, Parakeet was at 8.4, and Qwen3 at 5.3 on 41 sentences. The language
  told or found made no difference for Cohere and Parakeet. Whisper and GigaAM
  did not finish in the 25 to 30 s they were given there: not measured. The
  laptop was busy with builds: on its processor Cohere Transcribe 2 was 3 times
  faster than the voice, and on its card from 8 to 26 times. With the memory of
  the card taken by another program, a model is loaded on the processor.
- **Putting right what was heard wrong** was tried on the same sentences, by
  scripts that are not kept. A list learned from one voice and limited to the
  words of code took Cohere Transcribe 2 from about 5.2 to 4.6 on the other
  voice, and did no harm to the 60 other sentences; a list that learned
  everything spoiled 7 of them. A small language model on the computer (Qwen3.5 2B and
  4B, Ministral 3B) did worse than nothing when it wrote the text again. Held
  to the words of the list, the best of them, Qwen3.5 4B, put right 13 and
  spoiled 4 of the 48 sentences with words of code of Parakeet, and spoiled 3 of
  6 others, in about 3 s each. Claude Opus did the right
  thing on 7 of 10 sentences heard wrong, and on 9 when a line said that the
  message was dictated; on 12 that were right, the line led it nowhere wrong,
  and made it check more on two or three of them. Long work was not tried. That line is now in the window, in English,
  which was as good on the same 10 sentences. The list is too: tried in window
  tests, and with Cohere Transcribe 2 Nano on one synthetic sentence, written
  right once it had been corrected. The same word can be heard in several ways,
  "ortri" and "hors-tri" for one recording, and each is to be corrected once.
- **The other computer in the window** was tried in a window test only: a
  second daemon in the test process, behind the socket the link gives each
  computer, and a stand-in for `link.sock` that says what a link says. Its
  repository with the same first commit was shown once, its worktree below,
  its question in the panel, a worktree started there from the arrow and
  merged into the main branch there, by what the window sends rather than
  by clicks, one of its tabs closed after a question that named it, what it
  had kept, as it was, once it stopped, and the computer
  reached again once the link said it heard it. Its main
  working tree was there as soon as it answered, with nothing that ran on it,
  and a terminal was started there by clicks. The other ways of trying
  again, when it connects to this one or on a click, are not tried, nor the
  window with the real link, nor between two computers. A worktree there that
  main had moved on from was merged by clicks: its tests ran there, in view of
  this window, which told that it was merged. An agent that repairs such a merge
  there, and a worktree there merged once reviewed, are not tried. A computer
  that hangs up when it is asked for its worktrees keeps its sessions and their
  tabs, and the window says what may be wrong.
- **The icon for every computer** was tried on 2026-12-26 in tests of the
  real icon on a session bus of its own, with a second daemon where the link
  gives its socket and a stand-in for `link.sock`: what it counts, the line
  of a session that waits there, notifications that name the computer, taken
  back once they are of no use, a click that opens the window on that
  session, a computer that takes the connection and never answers while this
  one goes on being told of, one lost and found again without a word told
  twice, across a restart of the icon too, and one forgotten. A window test
  shows a session of another computer once that one answers, and has the
  window tell of it without an icon. By hand, with the real icon and two
  real links on 127.0.0.1: the other computer counted, its daemon replaced,
  stopped without the icon starting it again, and started again; its link
  stopped and run again; this computer offline and back. Not tried: a
  notification through two real links, two real computers, one that sleeps
  and wakes up, and a panel.
- **The page "Computers"** was tried in a window test with two real links,
  each with directories of its own and a port of 127.0.0.1: the page opened
  from the indicator, a pairing asked there and joined by the other link from
  its command line, the same code on both, this computer closed and opened
  again at once, the other computer disconnected from its menu and
  connected again from its line, this computer offline and open again, and
  the other computer forgotten after the question. In the tests of the link,
  a computer disconnected while connected is hung up on and refused both
  ways, with words that say so on each, until it is connected again; offline,
  a computer hangs up on the others, binds nothing, reaches nobody and pairs
  with none, and is reached again once it is left. Opening this computer
  again at once after closing it found the port still held by the
  connections of the endpoint closed a moment before, which is fixed. Through the socket of the
  link, as the window asks it, a pairing refused on either side keeps
  nothing. Not tried: joining from the page with a line, and
  "Restart the link".
  Replacing a link of another build was tried through `gypaete daemon
  restart`. The autostart entry was tried in a test whose
  directories are laid out as the user's, not in a real session.
- **Two versions together** were tried on 2026-12-31 with
  `scripts/compatibility`, all on one computer: these programs with those of
  09946d5, of the same morning, whose protocols are nearly the same, in both
  directions: a client and a daemon, a session kept by the other daemon, the
  data directory, two links that pair on the loopback interface; and with those of 53fd893,
  of 2026-12-25, which know nothing of the page of a project and are said to
  be older. No incompatibility was found. A request that was given another
  number on purpose, its own one reserved, was found by the comparison of the
  schemas and by the programs. The choice of versions by their tags was tried
  in a clone with tags of its own. The page "Computers" with a computer
  behind, one ahead and one built from another commit was tried in a window
  test, with stand-ins.
  Not tried: the window and the icon of one version with the programs of the
  other, the files the window keeps, and two real computers.
- **A computer behind its firewall** was tried by hand on 2026-12-26 with two
  links on one computer, each in a network namespace of its own, joined by a
  virtual cable, with a firewall that lets mDNS in and may close UDP port
  7393. Each is listed on the other after about five seconds. Paired from the
  one whose port is closed, they pair; asked of that one, the pairing ends
  after 15 seconds and says that its firewall probably closes the port, and
  how to open it. A paired computer that is heard and does not answer says the
  same. Not tried: two real computers, ufw and firewalld.
- **Pairing from the list of the page** was tried on 2026-12-26 in tests of the
  link, on 127.0.0.1 and without mDNS: a computer whose page is shown is
  asked and pairs, one yes keeps nothing, the port closes once the page is
  left, a second computer is told to wait, one that was refused is turned
  away, everyone is after three requests until the page is opened again, a
  late yes says nothing of the next request, a page that is left refuses, and
  a request without a line neither gets in where a line is shown nor uses it
  up. In window tests, a request is shown on the page, refused and accepted,
  and a click on a computer of the list asks it, with a stand-in for the link.
  By hand, with mDNS, between the two network namespaces said above: each
  lists the other after five seconds, and pairs; one whose page is left stays
  listed some twenty seconds; clicked on both while the firewall of one lets
  nothing in, they pair; a link of the build before is listed while it shows
  its line and joined, and does not list this one. Not tried: two real
  computers, their router or their Wi-Fi, which may keep mDNS from one to the
  other, and two windows at once.
- **Main branches that follow each other** were tried in tests only. With two
  links and two daemons on one computer, each with directories of its own and
  a port of 127.0.0.1: a commit on either reaches the other, only the main
  branch is given, the two parted while one was offline and said so once
  together, `gypaete repo join` on one and the other followed; a repository
  that is not known, a path, a computer that is not paired or is disconnected
  are refused, and so is a push. With two daemons and a stand-in for the link:
  a file in the way, worktrees made late, a join with tests that fail, then
  pass, one without tests, and one that conflicts, handed to a stand-in for
  Claude Code. In a window test, whose other computer is away: the words, the
  "Join" button and the page of its tests. Not tried: two real computers,
  a large repository or a slow network, a real agent on a conflict, and
  "Bring forward" by a click.
- **Merging** was tried on 2026-12-25 on a throwaway repository with a
  `.gypaete/check`, with Claude Code 2.1.347 on Haiku 5.5 in the worktrees,
  driven through the client protocol as the window drives it, not by clicks
  in a window: one worktree alone, sets merged at once, worktrees made late by
  a commit on main with and without a conflict, sets that went on through
  their conflicts for two rounds, a check that failed and was repaired, agents
  interrupted or closed, the daemon restarted or stopped in the middle, and
  main moved by hand in the middle. What the window shows of it was looked at
  in the pictures of its tests only.
- **Messages written to an agent** are held while its line is not seen empty. The
  pet of Claude Code (`/buddy`), drawn beside the line, kept every message held
  for ever; the line is now read between its two rules only, as far as they go.
  This is tested on screens made by hand with the pet and its bubble, on a dark
  and a light palette, not yet seen with the real Claude Code showing the pet.
- **In daily work:** the owner said on 2026-12-25 that Gypaete is the tool they
  use every day, with Claude Code on NixOS. That covers the daemon, the
  sessions, the worktrees and the status of agents, not each thing listed above.
  The [roadmap](roadmap.md) says what came out of using it.
