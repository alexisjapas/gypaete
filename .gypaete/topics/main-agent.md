# The main agent on the page of its project

- Kind: feature
- Stage: trial
- Meant to last: yes
- Theme: Following projects
- Needs: conversation-view

Talk to the agent of the main working tree on the page of its project, and not only in a tab: say what one wants, and it adds to the roadmap, starts topics and says where things are. Little by little the page of the project is enough to lead all of it, and one watches it move forward.

## Steps

- [ ] Drawings, light and dark, of where the conversation is on the page, for the owner to choose
- [x] The conversation with the agent of the main working tree in a block of the page, the same as in its tab
- [x] Something asked there when no agent is in the main working tree starts one
- [x] It adds a topic to the roadmap and changes one, as it is asked, and the page shows it at once
- [x] It proposes to start topics, which the owner starts with a click
- [x] A button to speak to it, once the window dictates
- [ ] Used to lead a project for real

## To be thought through

- **What it does by itself.** Writing a topic is undone easily; starting agents
  costs, and merging is the owner's. Today an agent proposes and the owner
  starts.
- **What it commits.** A topic is a file of the repository, which agents that
  start in a new worktree see only once it is committed in the main branch.
- **How long it goes on.** One conversation that lasts for weeks fills its
  memory: it has to find the state of the project from the files and from
  Gypaete, not from what it remembers.
- **The voice** is the topic `voice`. The block is useful before it, with the
  keyboard.

## To try

### Lead the project for a day from its page

- Open: The page of a project that has topics, in a wide window, with no agent in its main working tree.
- Do: Write what you want for it, in the box on the right. Then ask for something later, for something now, and where things are.
- Expect: What is for later is a topic on the page at once, committed alone. What is for now is a card over the box, and "Start" on it opens an agent in a worktree of its own.

### Say it instead of writing it

- Open: The same page, with a model chosen under "Dictation" in the settings.
- Do: Click "Dictate" under the box, before any agent is there and then again once one is. Read what was written and send it.
- Expect: What you said is in the box and is not sent before you do. In a narrow window, "Dictate" is beside the line under the page.

### Leave the box while it works

- Open: The page, while the agent of the conversation works.
- Do: Click in the box, press Escape, then use the arrows.
- Expect: The arrows go from topic to topic and the agent goes on: only "Stop" stops it. In its tab, Escape still does.

### Bring an agent from its terminal

- Open: The page, with an agent of the main working tree that runs in its terminal.
- Do: Click "Talk to it here". If you are asked whether you trust the files, choose "Use its terminal" the first time, and then start over.
- Expect: The button is still there after you refused. Once you trust them, the same conversation goes on beside the page.
