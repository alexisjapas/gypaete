# Agents as conversations

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Agents

Show an agent as a conversation drawn by Gypaete, in its own look, instead of
the terminal interface of its maker. Whole messages go between two computers,
not each character. The terminal stays, for shells, for the other agents and
for what the new view cannot do. Claude Code first.

## Steps

- [x] What the real Claude Code can do without its terminal, tried, and what is lost
- [x] Drawings, light and dark, for the owner to choose
- [x] The decision record, accepted by the owner
- [x] A prototype: Claude Code, a new session, behind a choice, the terminal staying the default
- [x] What goes between two computers, measured before and after
- [ ] Used for real work, and between two real computers

## For the phone

The client for the phone needs the same messages. They are made once, in the
protocol, and what turns them into lines to show is in the library the clients
share, not in the window.

## To try

### Give real work to an agent without its terminal

- Open: "Settings", with "Draw the conversation" on, then the "+" of a repository.
- Do: Ask for a change you need, allow what it asks, answer a question, and stop it once in the middle.
- Expect: You see all that it asks to do before you allow it, it goes on after each answer, and it stops when you say so.

### Go to the terminal and back

- Open: An agent shown as a conversation, at rest.
- Do: Click "Terminal", at the end of the tabs, tell it something there, then click "Conversation" and ask it what you just said.
- Expect: It remembers it. The page says that what was said in the terminal is not shown.

### Follow one on your other computer

- Open: The window, with your other computer connected and an agent there shown as a conversation.
- Do: Read what it does, write to it, and allow something it asks.
- Expect: It is as quick to read and to answer as one of this computer.
