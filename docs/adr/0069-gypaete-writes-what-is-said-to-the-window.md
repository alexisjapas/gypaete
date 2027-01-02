# ADR-0069: Gypaete writes what is said to the window, and no microphone crosses the link

- Status: Accepted
- Date: 2026-12-26
- Refines: [ADR-0050](0050-other-computers-are-reached-through-a-link-program-over-iroh.md)

**In short.** The window listens on the computer it is on, turns the voice into
text there, and puts the text in the terminal, whatever runs in it and wherever
it runs. The program that recognizes comes first, alone, so that the owner
hears of its quality on their own voice before the window is touched.

## Context

The owner dictates with the voice mode of Claude Code. From the laptop, in a
session of the desktop computer, it is the desktop computer that listens. On
2026-12-26 they asked that the microphone be the one of the computer they are
at, and then whether a voice system of our own, above Claude Code and Codex,
would help.

**What Claude Code does**, read in its documentation and tried that day with
the version 2.1.358:

- It records with the computer it runs on: "a local microphone: voice dictation
  does not work in cloud sessions or SSH sessions". It has no setting for
  another device, and what is said is sent to Anthropic to be written.
- On Linux it opens the default device of ALSA, which PipeWire answers here.
  Cut off from every sound device, with a PipeWire of its own whose only
  microphone was a file, it recorded that file: a sentence made by a speech
  synthesizer was written in its prompt. **So the microphone of the laptop
  could be given to it.** The microphone of the owner was never opened.

**What a local recognizer does**, tried on the desktop computer (Ryzen 7
7800X3D), without its graphics card, on one French sentence of 12 seconds made
by a synthesizer: Whisper large-v3-turbo, 574 MB, took 4.2 s with 8 threads
and 5.3 s with 4, loading included. The French was right but for one word;
"crate gypaete-daemon" and "commit" were not. Given these words beforehand, it
got "crate" and not the others. A synthetic voice proves nothing about the one
of the owner.

**What others do**, read that day. Orca dictates into the terminal of any
agent, with a recognizer on the computer, Parakeet TDT v3 being the one it
recommends. VS Code does it too, and says that this works in remote workspaces
"because speech recognition runs on the local VS Code client", where the voice
mode of Claude Code does not. Codex has no dictation in its terminal: it was
removed in March 2026.

**Which recognizers there are**, by what was published then, none of which was
verified here but the first. The list that was built since is
[below](#the-models):

| | Download | Wrong words in French | Speed on the processor of a laptop | Licence |
|---|---|---|---|---|
| Whisper large-v3-turbo | 536 MB | 5.5% | 1.15 times the voice | MIT |
| Parakeet TDT 0.6b v3 | 485 MB | 5.2 to 5.3% | 14 times | CC-BY-4.0 |
| Cohere Transcribe 2 Nano | 335 MB | 4.3 to 4.9% | 23 times | Apache-2.0 |

These are sentences read aloud (FLEURS), on a Ryzen 7 4750U. French with
English words of code in it is harder for all of them, and no figure for it was
found. One crate, `transcribe-cpp` (MIT), runs the three.

## The ways

| | The microphone of the laptop is carried to the desktop computer | Gypaete listens on the laptop, the text is sent | A tool of the laptop types in the window |
|---|---|---|---|
| Works with | Claude Code, and what records by itself | every agent, every terminal | everything |
| What crosses the link | the voice, 32 kB/s uncompressed while one speaks | the text | the text |
| Who hears the voice | Anthropic, as today | nobody: it stays on the laptop | depends on the tool |
| A new way for the other computer to open the microphone | yes, to be guarded | no | no |
| Quality | the one the owner knows | to be tried | to be tried |
| To build | a virtual microphone on each computer, its guards, the way between | the key, the recording, the recognizer, its model to download | nothing |
| Breaks when | Claude Code records in another way; on macOS there is no such device without a driver | rarely: only Gypaete is involved | the tool or the desktop changes |

## Decision

**No microphone crosses the link.** The protocol has no request that opens one,
so nothing new has to be guarded. It does not make the microphone out of reach
of a paired computer: pairing gives a shell
([ADR-0051](0051-two-computers-are-paired-by-a-code-shown-on-both.md)), and a
shell can start a program that records. This record adds no quieter way.

**Gypaete dictates in its window.** A key held or tapped, another one than the
space bar that Claude Code takes, records on the computer of the window. The
text is pasted in the terminal that has the keys, and never sent with Enter: the
user reads it first. While it records, the window shows it, and it stops when
the window or the terminal loses the keys. Recognition runs on that computer,
without an account; the voice is not kept. It is off until the user turns it
on, which is when the model is downloaded, after its size was said.

**In this order:**

1. Built on 2026-12-26: the program that recognizes, alone,
   `gypaete voice try`. In a terminal of the laptop, the owner
   speaks and reads what each of two or three models wrote, and how long it
   took. It says which one to keep, or that none is good enough. It is apart
   from the window, as the link is, so that it weighs nothing for who does not
   use it.
2. The dictation of the window: the key, the sign that it records, the
   text in the field that has the keys, the page of the menu where a model is
   downloaded, chosen and removed, the words of code the user wants known
   where the model takes such a list. Built on 2027-01-02, but for these
   words, before the owner said which model is good enough: local dictation had
   become a priority, and it is off until a model is chosen.
3. If no model is good enough, this record is taken up again, with the
   microphone carried to Claude Code as the other way, since it is known to
   work.

## The models

Added when the owner accepted this record, on 2026-12-26: they want to choose
the model, download it from the menu of the window, find the best that exist in
the list, with what each is the best at, what it weighs and the computer it
needs, and dictate in any field, such as the answer to a question.

**The list comes with Gypaete** (`crates/gypaete-voice/models.json`): for each
model, those words, its figures, and the file at a revision of its repository,
with its size and its SHA-256. What is downloaded is kept only if it is that
file, to the byte. The list changes with a version of Gypaete, and not by
itself: nobody else can change what a computer downloads and runs, and nothing
is asked of the network until a model is wanted.

**`scripts/voice-models` says when it is late.** It reads the catalogue of
transcribe.cpp, which measures every model its engine runs, French included,
and says which model none of the list is as right, as light and as fast as,
and which file is not there any more. Whoever works on Gypaete runs it before a
version, tries what it names, and changes the list. A new kind of model needs a
new version of the engine, which is why the list could not go faster than
Gypaete does.

On that day it had six, of the seventeen of that catalogue that write under
6.5 wrong words in 100 in French:

| | Best at | Download | Memory | Wrong words in French | Speed, laptop of 2020 |
|---|---|---|---|---|---|
| Cohere Transcribe 2 | the fewest wrong words | 1.4 GB | 1.5 GB | 3.7% | 6.4 times the voice |
| Parakeet Ultra | the balance; takes words beforehand | 486 MB | 0.95 GB | 4.7% | 14 |
| Qwen3-ASR 1.7B | the words of code; takes words beforehand | 1.3 GB | 1.7 GB | 4.5% | 3.1 |
| Cohere Transcribe 2 Nano | the fastest and the lightest | 335 MB | 0.45 GB | 4.9% | 23 |
| GigaAM Multilingual v2 | French for its size | 465 MB | 0.5 GB | 4.4% | 10 |
| Whisper large v3 turbo | 100 languages; takes words beforehand | 536 MB | 0.7 GB | 5.5% | 1.2 |

The wrong words and the speeds are published, the memory was measured here. The
first three are those `gypaete voice try` compares when none is named. Left out:
Voxtral Small, 3.9% for 14 GB; Voxtral Mini, 4.5% but slower than the voice on
that laptop; and Canary 1B v2, which Parakeet Ultra beats in all.

**The voice goes where one types.** In step 2 the text is put in the field
that has the keys: a terminal, the answer to a question, a comment, what a new
agent is asked.

## Consequences

- The dictation of Claude Code stays as it is on each computer, for who
  prefers it at the desk.
- One dictation for Claude Code, Codex and the shells, on both computers, and
  later on macOS.
- [product.md](../product.md) listed dictation among what Orca covers and
  Gypaete does not. It takes it on, with a recognizer and a list of models to
  keep up to date, and a model of 0.3 to 1.4 GB on the disk of who turns it
  on.
- The engine is in C++, in a program of its own. Nix builds it once, apart
  (`nix/transcribe-cpp.nix`), with a module for each generation of processors
  and one for graphics cards; cargo alone compiles it, which takes `cmake`.
- The laptop does the work, on battery as well. How much is seen in step 1.
- Pictures and files are the same question and are not answered here. Text
  that is pasted comes from the laptop already. A picture does not: Claude
  Code reads the clipboard of the computer it runs on. A file dropped on a
  terminal does nothing today, on any computer. Both would be a file sent over
  the link and its path pasted, for another decision.

## Alternatives considered

- **Carrying the microphone**, as the table says. It keeps the quality the
  owner knows and asks nothing of the laptop. It would need, for the owner
  not to be listened to: a setting on the computer whose microphone it is, off
  by default; a microphone opened only while the user is in that very session
  in that window and a program there records; a sign on the screen. Each is a
  guard to get right, where the other way has nothing to guard. And it gives
  no dictation to Codex nor to a shell.
- **The sound server of the laptop given to the session by its environment**
  (`PULSE_SERVER` over the link). The session keeps the environment it was
  started with, so it would listen to the laptop when the user is back at the
  desktop computer; and the whole sound of the laptop would be open to it.
- **A hosted recognizer.** Better at the words of code perhaps. An account, a
  price and the voice given to a third party, which
  [product.md](../product.md) excludes.
- **Remote Control of Claude Code**, from the browser of the laptop. It does
  not go through Gypaete, and its documentation says nothing of a dictation
  there.
- **A tool that exists**, such as Handy or voxtype, both MIT and in nixpkgs,
  that types in whichever window has the keys. Nothing to build, and the owner
  can use one now. On COSMIC the shortcuts of Handy are reported not to work
  without one set in the desktop
  ([#949](https://github.com/cjpais/Handy/issues/949)), and typing by another
  program had faults
  ([#3185](https://github.com/pop-os/cosmic-comp/issues/3185)). None was tried
  with Gypaete.
- **Nothing.** The owner speaks at the desk and types elsewhere.

## References

- [Voice dictation](https://code.claude.com/docs/en/voice-dictation) of Claude
  Code, read on 2026-12-26: "Voice dictation streams your recorded audio to
  Anthropic's servers for transcription."
- PipeWire 1.6.12, `libpipewire-module-pipe-tunnel`, for the microphone that
  was a file; bubblewrap, which took `/dev/snd` and the sound servers of the
  user away.
- whisper.cpp 1.9.5 with `ggml-large-v3-turbo-q5_0`. A second engine that comes
  with it, Parakeet TDT 0.6b v3, stopped on an error with the model that is
  published for it, and was not measured.
- Published figures:
  [measurements of transcribe.cpp](https://github.com/handy-computer/transcribe.cpp/tree/main/docs/models),
  the cards of [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)
  and [Cohere](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano).
- [Orca](https://orca.dev/docs/settings),
  [VS Code](https://code.visualstudio.com/docs/configure/accessibility/voice),
  [Codex](https://github.com/openai/codex/pull/16114).
