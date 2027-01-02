# Dictation in the window

- Kind: feature
- Stage: development
- Meant to last: yes
- Theme: Agents

Dictate to an agent in the window, without the voice mode of Claude Code: a conversation is drawn by Gypaete by default, and has none. What is said is written on the computer one is at, and the voice never leaves it. It has to be good enough, in French with English words of code in it, for one to speak rather than type.

## Steps

- [x] The recognizers compared from a terminal, and their list: `gypaete voice`
- [ ] The owner compares them on their own voice, and says which are good enough
- [x] The list read again: what came out since, and which tell the language by themselves, in sentences that mix two
- [x] The measure itself: `gypaete voice keep` and `gypaete voice measure`
- [ ] Real sentences of the owner, kept on their computer, with what should have been written
- [x] In the window: the key, the sign that it records, the text in the box for one to read before it is sent
- [x] The models in the settings: download, choose, remove; the language, told or found
- [ ] The words of the project and of the user told to the model beforehand, where it takes them
- [ ] What is often heard wrong is put right: a list that learns from what the user corrects
- [x] A very small local model that puts a sentence right: tried, and left out, since it spoils sentences that were right and takes up to 3 s
- [x] The agent told that a message was dictated: tried with and without
- [ ] The agent is told so by the window
- [ ] Used for real work

## What is decided

[ADR-0069](../../docs/adr/0069-gypaete-writes-what-is-said-to-the-window.md):
Gypaete listens on the computer of the window, and no microphone crosses the
link. The text goes in the field that has the keys and is never sent by itself.
The list of models comes with Gypaete, with what each is the best at.

In the window, Ctrl+Shift+Space opens the microphone and closes it, tapped or
held. It stops when what it was for loses the keys. Without a model chosen in the
settings, nothing is downloaded and nothing can be dictated.

## To be thought through

What was measured is in [status.md](../../docs/status.md), with synthetic
voices: only the voice of the owner settles it.

- **The language** makes no difference, told or found, for the models worth
  keeping. Told is safer for a sentence of a second or two.
- **Where a wrong word is put right.** Cohere Transcribe 2 takes no words
  beforehand, and still does as well as those that do. After it, a list that
  learns from what the user corrects, and only words of code: what it learns
  otherwise spoils other sentences.
- **Where the words come from.** The names of files, branches, topics and
  symbols of the project, and what the user typed or corrected before. They
  stay on the computer. What is kept of the corrections is for the owner to say.
- **What the agent is told.** One line after the message, only when it was
  dictated, helps it with the words heard wrong, and was not seen to harm.
  What it does to long work is not known.
