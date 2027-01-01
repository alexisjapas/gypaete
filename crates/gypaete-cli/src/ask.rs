//! What an agent asks its user with `gypaete ask` (ADR 0043): how it is
//! written, and what the command answers. An agent reads both.

use gypaete_client::{Ask, Query};

/// What `gypaete ask --help` prints. The format is told here, and not when a
/// conversation starts: only those that ask read it.
pub(crate) const HELP: &str = "\
Usage: gypaete ask [--read <file>] [--replaces <number>] \"<what it is about, in one line>\" <<'END'
What the user has to know to decide, in the language you speak with them.
They have not read your conversation, and may answer in a few days: say what
is so today, what it changes for them, and what each way costs. Paragraphs,
# titles and - lists are laid out for them.

? One merge commit for each branch?
Why it is asked, in a sentence or two.
* Yes, only when several are merged together
- No, find another way

? A second question, only if it is worth asking by itself
* What you recommend
- Another way
END

The context comes first. Then one to four questions, answered together. Each
is a line that starts with ?, then why it is asked, then two to five choices,
a line each: * for the one you recommend, one at most, and - for the others.
The user can always answer in their own words: no choice is needed for that.

  --read <file>             A document to read before answering, such as a
                            decision record to accept. Its text is kept as
                            it is now. Write the context all the same: it is
                            what they read first. When you change the file
                            while the question is open, ask again with
                            --replaces
  --replaces <number>       Put this question in the place of one you asked
                            that is not answered yet, when it is no longer
                            what is to be decided. The user sees which one
                            it replaces. Asking again under the same title
                            does so too
  --answered <number> \"<what they decided>\"
                            The user answered this question in the terminal
  --withdraw <number> \"<why, in one line>\"
                            Take back a question you asked that is not
                            answered, when it no longer needs to be: the
                            user reads why where it was

Ask only what neither their request nor the repository settles, and that is
  new           a feature or a behavior nobody asked for, a whole new screen,
                another overall look
  structuring   expensive to reverse, or others build on it
  important     data, privacy, money, what they lose or can no longer do
or what the repository says is theirs, such as accepting a decision record.
The rest is yours to decide, in keeping with what is there: placement,
wording, colors, order, names, defaults. Do not add it to a question that is
worth asking: say at the end of your work the few that matter.

The command returns at once: end your turn then, or go on with what does not
depend on the answer.
";

/// Reads what is asked, as [`HELP`] says it is written. The error says what
/// is wrong with it.
pub(crate) fn parse(title: &str, text: &str) -> Result<Ask, String> {
    let mut context: Vec<&str> = Vec::new();
    let mut queries: Vec<Written> = Vec::new();
    for (line, number) in text.lines().zip(1..) {
        if let Some(asked) = marked(line, '?') {
            queries.push(Written {
                query: Query {
                    text: asked.to_owned(),
                    ..Query::default()
                },
                ..Written::default()
            });
            continue;
        }
        let Some(query) = queries.last_mut() else {
            context.push(line);
            continue;
        };
        query
            .take(line)
            .map_err(|why| format!("line {number}: {why}"))?;
    }
    if queries.is_empty() {
        return Err(
            "nothing is asked: a question is a line that starts with ?, and its choices are \
             lines that start with * or -"
                .to_owned(),
        );
    }
    Ok(Ask {
        title: title.to_owned(),
        context: context.join("\n").trim().to_owned(),
        queries: queries.into_iter().map(Written::done).collect(),
        document: None,
        replaces: None,
    })
}

/// A question, as far as it was read.
#[derive(Default)]
struct Written {
    query: Query,
    why: Vec<String>,
    /// An empty line came after the last choice: nothing goes on with it.
    ended: bool,
}

impl Written {
    fn take(&mut self, line: &str) -> Result<(), String> {
        let Query {
            choices,
            recommended,
            ..
        } = &mut self.query;
        if let Some(choice) = marked(line, '*') {
            if recommended.is_some() {
                return Err(
                    "a question has one choice that is recommended, with *, and the others \
                     start with -"
                        .to_owned(),
                );
            }
            *recommended = Some(choices.len());
            choices.push(choice.to_owned());
            self.ended = false;
        } else if let Some(choice) = marked(line, '-') {
            choices.push(choice.to_owned());
            self.ended = false;
        } else if line.trim().is_empty() {
            self.ended = !choices.is_empty();
            if choices.is_empty() {
                self.why.push(String::new());
            }
        } else if let Some(choice) = choices.last_mut() {
            if self.ended {
                return Err(
                    "this comes after the choices of a question: why it is asked goes before \
                     them, and the next question starts with ?"
                        .to_owned(),
                );
            }
            // A choice written on several lines.
            choice.push(' ');
            choice.push_str(line.trim());
        } else {
            self.why.push(line.to_owned());
        }
        Ok(())
    }

    fn done(self) -> Query {
        Query {
            why: self.why.join("\n").trim().to_owned(),
            ..self.query
        }
    }
}

/// What a line says after its mark, or nothing when it has another.
fn marked(line: &str, mark: char) -> Option<&str> {
    let rest = line.strip_prefix(mark)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// What the agent is told once its question is taken in. `is_told` when the
/// answer can be written to it, `ask` is how it typed the command, and
/// `others` are the questions it asked before that are still open: it is
/// the time to see whether this one makes any of them out of date, and it
/// is told so here rather than at the start of every conversation.
pub(crate) fn taken(number: u64, is_told: bool, ask: &str, others: &[(u64, String)]) -> String {
    let answer = if is_told {
        "the answer comes to you as a message, which can take long"
    } else {
        "the user brings you the answer, which can take long"
    };
    let mut taken = format!(
        "Question {number} is shown to the user in Gypaete. End your turn now, or go on with what \
         does not depend on it: {answer}. Do not wait for it and do not ask it again in your \
         text: say in one line that it is there. If they answer it in the terminal instead, note \
         what they decided: {ask} --answered {number} \"<what they decided>\""
    );
    if !others.is_empty() {
        let listed: Vec<String> = others
            .iter()
            .map(|(id, title)| format!("{id}: {title}"))
            .collect();
        taken.push_str(&format!(
            "\n\nYou asked these before, and they are still open:\n{}\nThe user is to read only \
             what is up to date: take back each that this one, or what you learned since, makes \
             out of date, with {ask} --withdraw <number> \"<why>\". Next time, ask with \
             --replaces <number> instead.",
            listed.join("\n")
        ));
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_read_with_its_context_and_its_choices() {
        let text = "\
# Today
Main moves alone.

- one
- two

? One merge commit for each branch?
Why it is asked.

In two parts.
* Yes, only when several
  are merged together
- No, find another way

? And then?
- Wait
- Go on
";
        let ask = parse("Merge together", text).expect("it is read");
        assert_eq!(ask.title, "Merge together");
        assert_eq!(ask.context, "# Today\nMain moves alone.\n\n- one\n- two");
        let [first, second] = &ask.queries[..] else {
            panic!("two are asked: {:?}", ask.queries);
        };
        assert_eq!(first.text, "One merge commit for each branch?");
        assert_eq!(first.why, "Why it is asked.\n\nIn two parts.");
        assert_eq!(
            first.choices,
            [
                "Yes, only when several are merged together",
                "No, find another way"
            ]
        );
        assert_eq!(first.recommended, Some(0));
        assert_eq!(
            (second.text.as_str(), second.why.as_str()),
            ("And then?", "")
        );
        assert_eq!(second.recommended, None);
        assert_eq!(second.choices, ["Wait", "Go on"]);
    }

    #[test]
    fn the_only_question_can_be_said_by_the_title() {
        let ask = parse("Accept ADR-0043", "?\n* Yes\n- No\n").expect("it is read");
        assert_eq!(ask.context, "");
        assert_eq!(ask.queries[0].text, "");
        assert_eq!(ask.queries[0].choices, ["Yes", "No"]);
    }

    #[test]
    fn what_is_not_written_so_is_said() {
        let refusal = |text| parse("Merge together", text).expect_err("it is refused");
        assert!(refusal("Do you agree?").contains("nothing is asked"));
        assert!(refusal("? Which?\n* This\n* That\n").starts_with("line 3: "));
        let after = refusal("? Which?\n* This\n- That\n\nBecause.\n");
        assert!(after.starts_with("line 5: "), "{after}");
    }

    #[test]
    fn an_agent_is_shown_what_else_it_asked() {
        let alone = taken(17, true, "gypaete ask", &[]);
        assert!(alone.contains("--answered 17"));
        assert!(!alone.contains("--withdraw"));
        let others = [
            (13, "Accept ADR-0050".to_owned()),
            (16, "Pair how".to_owned()),
        ];
        let with_others = taken(17, true, "gypaete ask", &others);
        assert!(with_others.contains("13: Accept ADR-0050\n16: Pair how\n"));
        assert!(with_others.contains("gypaete ask --withdraw <number>"));
    }

    /// An agent that writes what the help shows is understood.
    #[test]
    fn the_help_shows_what_is_read() {
        let shown = HELP
            .split_once("<<'END'\n")
            .and_then(|(_, rest)| rest.split_once("\nEND\n"))
            .expect("an example")
            .0;
        let ask = parse("Merge together", shown).expect("it is read");
        assert_eq!(ask.queries.len(), 2);
        assert!(ask.queries.iter().all(|query| query.recommended == Some(0)));
        assert!(ask.context.starts_with("What the user has to know"));
    }
}
