//! The repositories and their worktrees, as the daemon keeps them: listed,
//! added, moved, forgotten, and worktrees made, renamed, said to be ready
//! and removed.

use std::path::PathBuf;

use gpui::{Context, PathPromptOptions, Window, div, prelude::*};
use gypaete_client::{CreateSession, InWorktree, RepositoryInfo, WorktreeInfo};

use super::look::Look;
use super::{Compared, Said, Selection, Workspace, session_to_create};
use crate::computers::Computer;
use crate::describe;
use crate::drawn::Named as _;
use crate::marks::{self, LARGE_EYE};
use crate::menu::Runs;
use crate::places::{self, Place};
use crate::task_prompt::{RenamePrompt, WorktreePrompt};
use crate::theme::{PAGE_TITLE_SIZE, TITLE_FONT};
use crate::zoom::px;

/// Why a worktree is removed, with the commit the user agreed to.
pub(super) enum Removing {
    /// The user asked for it, whatever is there.
    Asked,
    /// It is merged first.
    Merge(String),
    /// Its work is merged already: it stays when that is no longer all there
    /// is to it.
    Finished(String),
}

impl Workspace {
    /// Asks the daemon of this computer again for the worktrees it knows,
    /// and its repositories, away from the UI thread. One question at a
    /// time: what changes meanwhile is asked for when the answer is there.
    pub(crate) fn list_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.client.is_none() {
            return;
        }
        if self.listing {
            self.listing_again = true;
            return;
        }
        self.listing = true;
        let daemons = self.daemons();
        let listing = cx.background_spawn(async move { daemons.list(&Computer::here()) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing = false;
                match listed {
                    Ok((worktrees, repositories)) => {
                        let here = Computer::here();
                        this.take_worktrees(&here, worktrees, repositories, window, cx);
                    }
                    Err(error) => {
                        log::warn!("cannot list the worktrees: {}", describe(&error));
                    }
                }
                if std::mem::take(&mut this.listing_again) {
                    this.list_worktrees(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes in what the daemon of a computer lists of its worktrees and
    /// repositories, in the place of what it listed before.
    pub(super) fn take_worktrees(
        &mut self,
        computer: &Computer,
        worktrees: Vec<WorktreeInfo>,
        repositories: Vec<RepositoryInfo>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.worktrees.clone();
        self.set_worktrees(computer, worktrees);
        // A daemon older than this window lists no repository with them.
        if !repositories.is_empty() || computer.is_here() {
            self.set_repositories(computer, repositories);
        }
        self.follow_merges(&before, window, cx);
        if computer.is_here() {
            self.tell_of_autos(&before, cx);
        }
        self.take_foresight(cx);
        self.forget_reviews();
        self.refresh_what_changed(computer.name(), &before, window, cx);
        places::arrange(&mut self.sessions, &self.worktrees);
        // A session that came meanwhile can be in a worktree made since: the
        // next answer tells.
        if !self.listing_again {
            self.note_what_was_removed();
        }
        self.withdraw_what_goes_on(window, cx);
        let left = self.leave_what_is_gone();
        // What could not be started because its directory is gone gives way
        // to what says so.
        let failed = matches!(
            &self.selection,
            Selection::Starting(shown, _) if shown.view.read(cx).failure().is_some()
        ) && self.is_missing(&self.place);
        if failed {
            self.selection = self.tab_to_show(&self.place);
        }
        if left || failed {
            self.show_selection(window, cx);
        }
    }

    /// Asks whether to remove a worktree. Whether its work is merged is
    /// asked of the daemon meanwhile, and said in the question.
    pub(super) fn ask_to_remove(
        &mut self,
        repository: String,
        worktree: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = (repository.clone(), worktree.clone());
        let answers = self.answers(&repository);
        let removal = Said::Removal {
            repository,
            worktree,
            ending: Vec::new(),
            compared: if answers {
                Compared::Asked
            } else {
                Compared::Unknown
            },
        };
        self.say(removal, window, cx);
        if !answers {
            return;
        }
        let client = self.daemons();
        let asked = place.clone();
        let comparing =
            cx.background_spawn(async move { client.compare_worktree(&asked.0, &asked.1) });
        cx.spawn(async move |this, cx| {
            let told = comparing.await.map_or(Compared::Unknown, Compared::Told);
            let _ = this.update(cx, |this, cx| {
                // The question may have been answered, or be another one.
                if let Some(Said::Removal {
                    repository,
                    worktree,
                    compared,
                    ..
                }) = &mut this.said
                    && (&*repository, &*worktree) == (&place.0, &place.1)
                {
                    *compared = told;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Asks what to call a new worktree, with a name to agree to: the
    /// daemon proposes one that nothing has. It is asked for first, away
    /// from the UI thread.
    pub(super) fn ask_for_worktree(
        &mut self,
        repository: String,
        runs: Runs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.answers(&repository) {
            self.reach_again(&repository, window, cx);
            return;
        }
        let client = self.daemons();
        if self.asking {
            return;
        }
        self.asking = true;
        let name = repository.clone();
        let proposing = cx.background_spawn(async move { client.propose_worktree(&name) });
        cx.spawn_in(window, async move |this, cx| {
            let proposed = proposing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.asking = false;
                let proposed = match proposed {
                    Ok(name) => name,
                    // A daemon older than this window has none to propose:
                    // it gives one to a worktree that is asked for without.
                    Err(error) if error.is_unsupported() => String::new(),
                    Err(error) => {
                        let refusal = Said::Refusal {
                            what: format!("No worktree can be made of {repository}"),
                            why: describe(&error),
                        };
                        this.say(refusal, window, cx);
                        // Its directory may be what is gone.
                        let computer = this.computer_of(&repository);
                        this.list_worktrees_of(computer, window, cx);
                        return;
                    }
                };
                this.prompt = None;
                this.renaming = None;
                this.said = None;
                this.menu = None;
                this.naming = Some(WorktreePrompt::new(repository, runs, &proposed));
                // What is typed is for the prompt, not for the terminal.
                window.focus(&this.focus_handle, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes a worktree of a repository, on the branch `name`, and opens a
    /// tab there. A branch that is new starts from what the main working
    /// tree has checked out. Without a name, the daemon gives one.
    /// `topic` is the one it is for, by its name, if it is for one.
    pub(super) fn new_worktree(
        &mut self,
        repository: String,
        name: String,
        topic: String,
        program: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(main) = self.worktree(&Place::new(&repository, "")) else {
            return;
        };
        let create = CreateSession {
            cwd: main.path.clone(),
            worktree: Some(InWorktree {
                repository: repository.clone(),
                branch: name,
                base: String::new(),
            }),
            topic,
            ..session_to_create(program)
        };
        self.start_for(create, None, Some(repository), window, cx);
    }

    /// Says that the work of the worktree at `path` is ready to be merged,
    /// or that it is not any more, away from the UI thread. The daemon
    /// checks that it can be merged, and what it refuses it for is said.
    pub(super) fn mark_ready(
        &mut self,
        name: String,
        repository: String,
        path: String,
        ready: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let computer = self.computer_of(&repository);
        let marking = cx.background_spawn(async move {
            if ready {
                daemons.mark_ready(&repository, &path, "", None).map(|_| ())
            } else {
                daemons.unmark_ready(&repository, &path)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let marked = marking.await;
            let _ = this.update_in(cx, |this, window, cx| match marked {
                // As for a worktree: asked without waiting to be told.
                Ok(()) => this.list_worktrees_of(computer, window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: if ready {
                            format!("{name} is not ready to merge")
                        } else {
                            format!("{name} is still marked as ready")
                        },
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Whether the work of the worktrees of a repository is reviewed when it
    /// is ready: as the daemon said with them, and so until it says.
    pub(crate) fn is_reviewed(&self, repository: &str) -> bool {
        self.worktree(&Place::new(repository, ""))
            .is_none_or(|main| main.reviewed)
    }

    /// Has the work of the worktrees of a repository reviewed when it is
    /// ready (ADR 0058), or not, away from the UI thread; a refusal is said.
    pub(crate) fn set_review(
        &mut self,
        repository: String,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let daemons = self.daemons();
        let computer = self.computer_of(&repository);
        let name = repository.clone();
        let setting = cx.background_spawn(async move { daemons.set_review(&name, on) });
        cx.spawn_in(window, async move |this, cx| {
            let set = setting.await;
            let _ = this.update_in(cx, |this, window, cx| match set {
                Ok(()) => this.list_worktrees_of(computer, window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("The review of {repository} is as it was"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Gives the branch of a worktree another name, away from the UI
    /// thread; a refusal is said. The daemon tells when it is done, and
    /// the list is asked for again then.
    pub(super) fn rename_branch(
        &mut self,
        asked: &RenamePrompt,
        branch: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let client = self.daemons();
        let computer = self.computer_of(&asked.repository);
        let (repository, worktree) = (asked.repository.clone(), asked.worktree.clone());
        let before = asked.branch.clone();
        let renaming = cx
            .background_spawn(async move { client.rename_branch(&repository, &worktree, &branch) });
        cx.spawn_in(window, async move |this, cx| {
            let renamed = renaming.await;
            let _ = this.update_in(cx, |this, window, cx| match renamed {
                // The daemon says that its worktrees changed: asked without
                // waiting to be told, all the same.
                Ok(()) => this.list_worktrees_of(computer.clone(), window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("The branch {before} was not renamed"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Makes the daemon forget a repository, away from the UI thread, and
    /// asks for the list again; a refusal is said. Nothing is deleted.
    pub(super) fn forget_repository(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let client = self.daemons();
        let computer = self.computer_of(&repository);
        let name = repository.clone();
        let forgetting = cx.background_spawn(async move { client.remove_repository(&name) });
        cx.spawn_in(window, async move |this, cx| {
            let forgotten = forgetting.await;
            let _ = this.update_in(cx, |this, window, cx| match forgotten {
                // As for a worktree: asked without waiting to be told.
                Ok(()) => this.list_worktrees_of(computer.clone(), window, cx),
                Err(error) => {
                    let refusal = Said::Refusal {
                        what: format!("{repository} was not forgotten"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Removes a worktree with the sessions there, away from the UI thread,
    /// and asks for the list again; a refusal is said. With `delete_branch`,
    /// its branch goes too, if it is merged. It is never forced: what git
    /// holds for work that is not committed stays.
    pub(super) fn remove_worktree(
        &mut self,
        repository: String,
        worktree: String,
        how: Removing,
        delete_branch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let client = self.daemons();
        let computer = self.computer_of(&repository);
        // The first steps can be done when another one is not.
        let done = match (matches!(how, Removing::Merge(_)), delete_branch) {
            (true, _) => "fully merged and removed",
            (false, true) => "fully removed",
            (false, false) => "removed",
        };
        let place = Place::new(&repository, &worktree);
        let heading = self.heading_of(&place);
        self.bones.leaves(place.clone());
        // Those the user was told of. The daemon refuses if there are more.
        let (mut close, inactive) = self.inside(&repository, &worktree);
        close.extend(inactive);
        let removing = cx.background_spawn(async move {
            match how {
                Removing::Merge(head) => {
                    client.merge_worktree(&repository, &worktree, &head, &close, delete_branch)
                }
                Removing::Finished(head) => {
                    client.remove_finished(&repository, &worktree, &head, &close, delete_branch)
                }
                Removing::Asked => {
                    client.remove_worktree(&repository, &worktree, false, &close, delete_branch)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let removed = removing.await;
            let _ = this.update_in(cx, |this, window, cx| match removed {
                // The daemon says that its worktrees changed, unless it is
                // older than this window: asked without waiting to be told.
                Ok(()) => {
                    this.bones.left(place, true);
                    this.list_worktrees_of(computer.clone(), window, cx);
                }
                Err(error) => {
                    this.bones.left(place, false);
                    let refusal = Said::Refusal {
                        what: format!("{heading} was not {done}"),
                        why: describe(&error),
                    };
                    this.say(refusal, window, cx);
                    // What it was refused for may not be shown yet.
                    this.list_worktrees_of(computer.clone(), window, cx);
                }
            });
        })
        .detach();
    }

    /// Asks for a folder with the dialog of the desktop, and makes the
    /// repository it is in known to the daemon.
    pub(crate) fn ask_for_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let otherwise = ". `gypaete repo add` adds a repository from a terminal";
        self.ask_for_folder("Add", otherwise, Self::add_repository, window, cx);
    }

    /// Asks for the folder a repository is in now, with the dialog of the
    /// desktop, and tells the daemon.
    pub(crate) fn ask_for_location(
        &mut self,
        repository: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let relocate = move |this: &mut Self, folder, window: &mut Window, cx: &mut Context<_>| {
            this.relocate_repository(repository, folder, window, cx);
        };
        self.ask_for_folder("It is here", "", relocate, window, cx);
    }

    /// Asks for a folder with the dialog of the desktop, whose button says
    /// `agree`, and does `then` with it. When there is no such dialog, what
    /// can be done `otherwise` is said.
    fn ask_for_folder(
        &mut self,
        agree: &'static str,
        otherwise: &'static str,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(agree.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(folders))) => {
                    if let Some(folder) = folders.into_iter().next() {
                        then(this, folder, window, cx);
                    }
                }
                // Nothing was chosen, or the dialog went away.
                Ok(Ok(None)) | Err(_) => {}
                Ok(Err(error)) => {
                    let refusal = Said::Refusal {
                        what: "No folder could be asked for".to_owned(),
                        why: format!("{error}{otherwise}"),
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Makes the repository a folder is in known to the daemon, away from
    /// the UI thread. It enters the list when the daemon says that the
    /// worktrees changed; a refusal is said.
    pub(crate) fn add_repository(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let adding = cx.background_spawn(async move {
            match folder.to_str() {
                Some(folder) => client
                    .add_repository(folder, "")
                    .map_err(|error| describe(&error)),
                None => Err(format!(
                    "the name of {} cannot be told to the daemon",
                    folder.display()
                )),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let added = adding.await;
            let _ = this.update_in(cx, |this, window, cx| match added {
                // As for a removal: a daemon older than this window does
                // not say that its repositories changed.
                Ok(added) => {
                    this.folds.unfold(&added.name);
                    this.list_worktrees(window, cx);
                }
                Err(why) => {
                    let refusal = Said::Refusal {
                        what: "The repository was not added".to_owned(),
                        why,
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Tells the daemon that a repository is now where a folder is, away
    /// from the UI thread, and asks for the list again; a refusal is said.
    pub(crate) fn relocate_repository(
        &mut self,
        repository: String,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = repository.clone();
        let relocating = cx.background_spawn(async move {
            match folder.to_str() {
                Some(folder) => client
                    .relocate_repository(&name, folder)
                    .map_err(|error| describe(&error)),
                None => Err(format!(
                    "the name of {} cannot be told to the daemon",
                    folder.display()
                )),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let relocated = relocating.await;
            let _ = this.update_in(cx, |this, window, cx| match relocated {
                // As for an addition: asked without waiting to be told.
                Ok(_) => this.list_worktrees(window, cx),
                Err(why) => {
                    let refusal = Said::Refusal {
                        what: format!("{repository} was not found there"),
                        why,
                    };
                    this.say(refusal, window, cx);
                }
            });
        })
        .detach();
    }

    /// Says that a worktree is being made: git may have many files to write.
    pub(super) fn making_a_worktree(&self, look: Look) -> impl IntoElement + use<> {
        self.turns.set(look.moves);
        div()
            .named(&self.drawn, || "making-a-worktree".to_owned())
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .when(!look.compact, |page| {
                page.child(marks::lids(LARGE_EYE, look.colors.working, look.turn))
            })
            .child(
                div()
                    .font_family(TITLE_FONT)
                    .text_size(PAGE_TITLE_SIZE)
                    .text_color(look.colors.text)
                    .child("Creating the worktree"),
            )
    }
}
