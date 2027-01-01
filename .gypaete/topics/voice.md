# Dictation in the window

- Kind: feature
- Stage: development
- Meant to last: yes
- Theme: Agents

Dictate to an agent in the window, without the voice mode of Claude Code: a conversation is drawn by Gypaete by default, and has none. What is said is written on the computer one is at, and the voice never leaves it. It has to be good enough, in French with English words of code in it, for one to speak rather than type.

## Steps

- [x] The recognizers compared from a terminal, and their list: `gypaete voice`
- [ ] The owner compares them on their own voice, and says which are good enough
- [ ] The list read again: what came out since, and which tell the language by themselves, in sentences that mix two
- [ ] A measure: real sentences of the owner, kept on their computer, with what should have been written, to tell whether a change is better
- [x] In the window: the key, the sign that it records, the text in the box for one to read before it is sent
- [x] The models in the settings: download, choose, remove; the language, told or found
- [ ] The words of the project and of the user told to the model beforehand, where it takes them
- [ ] What is often heard wrong is put right: a list that learns from what the user corrects
- [ ] A very small local model that puts a sentence right with the words of the project: tried against the measure, kept only if it is better and fast enough
- [ ] The agent knows that a message was dictated: tried with and without, for what it changes in its answers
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

- **The language.** Found by the model, or told by the user: a short sentence
  is easily taken for another language, and a sentence of French has words of
  English in it. Likely: found by itself, with the languages one speaks told
  once in the settings.
- **Where a wrong word is put right.** Before it is written (words told to the
  model), after it (a list of corrections, then a very small model), or by the
  agent. The first two cost nothing to the agent. What a model puts right can
  also change what was meant: what it changed has to be seen.
- **Where the words come from.** The names of files, branches, topics and
  symbols of the project, and what the user typed or corrected before. They
  stay on the computer.
- **What the agent is told.** Without a word, it takes a wrong word for what was
  meant. The fear is that saying so makes it answer less well. Likely: a few
  words with the message itself, only when it was dictated and not changed by
  hand since, rather than a rule for the whole conversation.
