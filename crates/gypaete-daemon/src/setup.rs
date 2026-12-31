//! What is set up in a project and what could be, for its page: a line for
//! each thing. Nothing of it has to be there, and Gypaete works without.
//!
//! [`facts`] looks at the repository: files that are read up to a limit, and
//! what git tells, without the network. [`lines`] decides from them what each
//! line says, and is the only place that does. [`requests`] has what an agent
//! is asked for those that need one. What the user said is not for
//! their project is kept by [`kept`], in the data directory: a repository is
//! never written to for that.
//!
//! As all that runs git, it is called from a thread of its own.

mod facts;
mod kept;
mod lines;
mod look;
mod requests;
mod scans;
mod versions;

pub(crate) use kept::put_aside;

use gypaete_proto::{ErrorReply, ServerReply, Setup, SetupAbout, SetupRequest};

use crate::repositories::{Repositories, failed, invalid, usable};

impl Repositories {
    /// Answers what a client asks about what is set up.
    pub(crate) fn about_setup(&self, request: SetupRequest) -> Result<ServerReply, ErrorReply> {
        let repository = &request.repository;
        match request.about {
            SetupAbout::Read => self.setup(repository).map(ServerReply::Setup),
            SetupAbout::Skip { key, skipped } => self
                .skip_setup(repository, &key, skipped)
                .map(|()| ServerReply::Ok),
        }
    }

    fn setup(&self, repository: &str) -> Result<Setup, ErrorReply> {
        let known = self.resolve(repository, None)?;
        let listed = self.listed(&known.path)?;
        let main = usable(&listed[0])?;
        let facts = facts::Facts::of(self.git.as_ref(), main)
            .map_err(|error| failed(format!("{} cannot be read: {error}", main.path.display())))?;
        let skipped = kept::skipped(self.data_dir(), &known.name)?;
        let mut lines = lines::lines(&facts);
        for line in &mut lines {
            line.skipped = skipped.contains(&line.key);
            line.agent = requests::agent(&line.key, line.state, &facts);
        }
        Ok(Setup { lines })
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
