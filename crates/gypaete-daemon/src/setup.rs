//! What is set up in a project and what could be, for its page: a line for
//! each thing. Nothing of it has to be there, and Gypaete works without.
//!
//! [`facts`] looks at the repository: files that are read up to a limit, and
//! what git tells, without the network. [`lines`] decides from them what each
//! line says, and is the only place that does. [`requests`] has what an agent
//! is asked for those that need one, and [`direct`] what Gypaete does by
//! itself once the user agreed to it. What the user said is not for
//! their project is kept by [`kept`], in the data directory: a repository is
//! never written to for that.
//!
//! As all that runs git, it is called from a thread of its own.

mod audits;
mod committed;
mod direct;
mod facts;
mod forge;
mod kept;
mod lines;
mod look;
mod own;
mod programs;
mod release;
mod requests;
mod scans;
mod shown;
mod versions;

pub(crate) use audits::Audits;
pub(crate) use kept::put_aside;
pub(crate) use programs::Programs;
pub(crate) use scans::Histories;

use gypaete_proto::{
    ErrorReply, ServerReply, Setup, SetupAbout, SetupRequest, SetupState as State,
};

use self::facts::Facts;
use crate::repositories::{Known, Repositories, failed, invalid, name_of, usable};

impl Repositories {
    /// Answers what a client asks about what is set up.
    pub(crate) fn about_setup(&self, request: SetupRequest) -> Result<ServerReply, ErrorReply> {
        let repository = &request.repository;
        match request.about {
            SetupAbout::Read => self.setup(repository).map(ServerReply::Setup),
            SetupAbout::Skip { key, skipped } => self
                .skip_setup(repository, &key, skipped)
                .map(|()| ServerReply::Ok),
            SetupAbout::Settle { key, seen } => self
                .settle_setup(repository, &key, &seen)
                .map(ServerReply::SetupDone),
            SetupAbout::PlanVersion { name } => self
                .plan_version(repository, &name)
                .map(|plan| ServerReply::VersionPlan(Box::new(plan))),
            SetupAbout::MakeVersion(made) => self
                .make_version(repository, &made)
                .map(ServerReply::SetupDone),
        }
    }

    fn setup(&self, repository: &str) -> Result<Setup, ErrorReply> {
        let (known, facts) = self.facts_of(repository)?;
        // What cannot be read is not shown as if nothing had been said.
        kept::skipped(self.data_dir(), &known.name)?;
        let mut lines = lines::lines(&facts);
        for line in &mut lines {
            line.skipped = facts.skipped.contains(&line.key);
            let direct = direct::plan(&line.key, &facts, &known.name, &self.programs);
            if line.skipped {
                if facts.is_kept_here(&line.key) {
                    line.found = "What is kept on this computer for it is still used".to_owned();
                }
                line.direct = direct.map(|plan| plan.told);
                continue;
            }
            // It was used until the history was written again, for one.
            if facts
                .own
                .get(line.key.as_str())
                .is_some_and(|own| own.of_another)
            {
                line.found.push_str(
                    ". What is kept on this computer for it is not used: it is for a project that \
                     began with other commits than those that are here",
                );
            }
            let made_on = direct.as_ref().and_then(direct::Plan::branch);
            let mut branch = made_on.map(str::to_owned);
            line.direct = direct.map(|plan| plan.told);
            if !own::files_of(&line.key).is_empty() && !facts.has_its_own(&line.key) {
                line.implies.push(
                    "Written by an agent, it waits in a worktree: you merge it in the project, or \
                     keep it on this computer only."
                        .to_owned(),
                );
            }
            // An agent is for what cannot be done without one, or for what
            // was found.
            let is_looked_for = matches!(line.key.as_str(), "dependencies" | "history");
            if line.direct.is_none() || is_looked_for && line.state == State::ToCorrect {
                line.agent = requests::agent(&line.key, line.state, &facts);
                branch = branch.or(line.agent.as_ref().map(|agent| agent.branch.clone()));
            }
            if branch.is_none() && !facts.has_its_own(&line.key) {
                let mut branches = requests::BRANCHES.into_iter();
                let asked = branches.find(|(key, _)| *key == line.key);
                branch = asked.map(|(_, branch)| branch.to_owned());
            }
            line.under_way = branch
                .and_then(|branch| facts.worktree_for(&branch))
                .unwrap_or_default();
            if let Some(direct) = &mut line.direct
                && made_on.is_some()
                && !line.under_way.is_empty()
            {
                direct.label.push_str(" again");
            }
            if line.key == "online"
                && let Some(needs) = direct::to_put_online(&facts, &self.programs)
            {
                line.needs = needs;
            }
            if line.key == "shared-instructions"
                && line.state == State::Missing
                && let Some(name) = direct::to_commit(&facts)
            {
                line.agent = None;
                line.needs = format!(
                    "Commit {name} as it is in the main folder first: this is done in a \
                     worktree, which has only what is committed."
                );
            }
        }
        Ok(Setup { lines })
    }

    /// What is found now in a repository.
    fn facts_of(&self, repository: &str) -> Result<(Known, Facts), ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let mut facts = Facts::of(self.offline(), main, &self.audits)
            .map_err(|error| failed(format!("{} cannot be read: {error}", main.path.display())))?;
        let attached = listed.iter().enumerate().skip(1);
        facts.worktrees = attached
            .filter_map(|(at, one)| Some((one.branch.clone()?, name_of(at, one))))
            .collect();
        facts.skipped = kept::skipped(self.data_dir(), &known.name).unwrap_or_default();
        self.look_for_scans(&known, &mut facts);
        self.look_for_own(&known.name, &main.path, &mut facts, |name| {
            let mut attached = listed.iter().enumerate().skip(1);
            let found = attached.find(|(at, one)| name_of(*at, one) == name);
            found.map(|(_, one)| one.path.clone())
        });
        Ok((known, facts))
    }

    fn skip_setup(&self, repository: &str, key: &str, skipped: bool) -> Result<(), ErrorReply> {
        // One that is not known can be of a later Gypaete.
        if !lines::KEYS.contains(&key) {
            return Err(invalid(format!("nothing that is set up is called {key:?}")));
        }
        let known = self.resolve(repository, None)?;
        kept::skip(self.data_dir(), &known.name, key, skipped)
    }
}

#[cfg(test)]
mod tests;
