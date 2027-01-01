//! What is taken over of a command line, when the conversation of an agent
//! is taken up again.

/// How many words an option takes after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Takes {
    Nothing,
    One,
    /// Every word up to the next option.
    Several,
}

/// The options of `args` that are in `known`, each with the words it takes.
///
/// Whatever is not there is left out. The first request and what chose a
/// conversation must be: the request would be made a second time, and the
/// conversation is the one to go on with. An option that is not known is
/// left out as well, with the word after it, which may be its value: what
/// is left is then always a command line the agent accepts.
pub(crate) fn kept(args: &[String], known: &[(&str, Takes)]) -> Vec<String> {
    let is_option = |word: &str| word.starts_with('-') && word != "-";
    let mut kept = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        // What follows is the first request, whatever it looks like.
        if arg == "--" {
            break;
        }
        // `--option=value` is one word, whatever the option takes, and so
        // is `-ovalue`.
        let name = if arg.starts_with("--") {
            arg.split_once('=').map_or(arg.as_str(), |(name, _)| name)
        } else {
            arg.char_indices()
                .nth(2)
                .map_or(arg.as_str(), |(end, _)| &arg[..end])
        };
        let takes = known
            .iter()
            .find(|(option, _)| *option == name)
            .map(|(_, takes)| *takes);
        let Some(takes) = takes else {
            // Not kept. An option that is not known may take the word
            // after it: that word is left out with it, by the next turn of
            // this loop, where it is not an option either.
            continue;
        };
        kept.push(arg.clone());
        if name.len() != arg.len() {
            continue;
        }
        match takes {
            Takes::Nothing => {}
            Takes::One => kept.extend(args.next().cloned()),
            Takes::Several => {
                while let Some(value) = args.next_if(|word| !is_option(word)) {
                    kept.push(value.clone());
                }
            }
        }
    }
    kept
}

/// The options of `args`, and the message after them that an agent is to
/// start on: what follows `--`, or the words that are of no option. A word
/// after an option that is not `known` is taken for its value.
pub(crate) fn without_message(args: &[String], known: &[(&str, Takes)]) -> (Vec<String>, String) {
    let mut options = Vec::new();
    let mut message = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(arg) = args.next() {
        if arg == "--" {
            message.extend(args.by_ref().map(String::as_str));
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            message.push(arg.as_str());
            continue;
        }
        options.push(arg.clone());
        if arg.contains('=') {
            continue;
        }
        let takes = known
            .iter()
            .find(|(option, _)| option == arg)
            .map_or(Takes::One, |(_, takes)| *takes);
        let values = match takes {
            Takes::Nothing => 0,
            Takes::One => 1,
            Takes::Several => usize::MAX,
        };
        for _ in 0..values {
            match args.next_if(|word| !word.starts_with('-')) {
                Some(value) => options.push(value.clone()),
                None => break,
            }
        }
    }
    (options, message.join(" "))
}
