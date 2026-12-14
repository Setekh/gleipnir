//! A suggestion that opens a block after a condition in parentheses, as `if (ready) {` does,
//! closes those parentheses first. The file's suggestions are copied from lines that may have had
//! none, and a small model miscounts, so `if (rl.IsMouseButto` would otherwise go on
//! `nDown(.RIGHT) {`, a `)` short.

/// What starts a statement whose condition may be in parentheses before its block.
const KEYWORDS: [&str; 10] = [
    "if", "for", "while", "switch", "when", "match", "elif", "catch", "foreach", "with",
];

/// Where the parenthesis that opens the condition is in `typed`, the line up to the cursor, if
/// the line starts with a keyword and one: `if (`, `} else if (`, `while(`.
fn condition_opener(typed: &str) -> Option<usize> {
    let mut rest = typed.trim_start();
    for lead in ["}", "else"] {
        rest = rest.strip_prefix(lead).unwrap_or(rest).trim_start();
    }
    let keyword = KEYWORDS.iter().find(|k| {
        rest.strip_prefix(**k)
            .is_some_and(|after| after.trim_start().starts_with('('))
    })?;
    let after = &rest[keyword.len()..];
    Some(typed.len() - after.trim_start().len())
}

/// The brackets `text` opens and leaves open, outermost first, as (opener, where). None where
/// it closes one it didn't open, or the wrong one. Brackets in strings and characters don't
/// count.
fn left_open(text: &str) -> Option<Vec<(char, usize)>> {
    let mut open = Vec::new();
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '`' => quote = Some(c),
            // A character, like '(', rather than an apostrophe or a lifetime.
            '\'' if text[at + 1..]
                .chars()
                .nth(1)
                .is_some_and(|after| after == '\'') =>
            {
                chars.next();
                chars.next();
            }
            '(' | '[' | '{' => open.push((c, at)),
            ')' | ']' | '}' => {
                let opener = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if open.pop()?.0 != opener {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(open)
}

/// `suggestion`, for after `typed` on its line, with the condition's parentheses closed before
/// the block it opens, where it left them open.
pub fn close_condition(typed: &str, suggestion: String) -> String {
    let Some(opener) = condition_opener(typed) else {
        return suggestion;
    };
    // The suggestion's first line, up to the `{` that ends it, and the condition before that.
    let line_end = suggestion.find('\n').unwrap_or(suggestion.len());
    let Some(before_block) = suggestion[..line_end].trim_end().strip_suffix('{') else {
        return suggestion;
    };
    let condition = before_block.trim_end();
    // The block opens after a whole expression, not in the middle of one, as `call({` does.
    let whole = condition
        .chars()
        .next_back()
        .or_else(|| typed.trim_end().chars().next_back())
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | ')' | ']' | '"' | '\'' | '`'));
    if !whole {
        return suggestion;
    }
    let Some(open) = left_open(&format!("{}{condition}", &typed[opener..])) else {
        return suggestion;
    };
    // Only the condition's own, and what's open inside it; never a brace.
    if open.first().is_none_or(|(_, at)| *at != 0) || open.iter().any(|(c, _)| *c == '{') {
        return suggestion;
    }
    let closers: String = open
        .iter()
        .rev()
        .map(|(c, _)| if *c == '(' { ')' } else { ']' })
        .collect();
    format!("{condition}{closers}{}", &suggestion[condition.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(typed: &str, suggestion: &str) -> String {
        close_condition(typed, suggestion.to_string())
    }

    #[test]
    fn a_condition_in_parentheses_is_closed_before_its_block() {
        assert_eq!(
            closed("\tif (rl.IsMouseButto", "nDown(.RIGHT) {"),
            "nDown(.RIGHT)) {"
        );
        assert_eq!(
            closed("if(rl.IsMouseButtonDown", "(button =.RIGHT) {"),
            "(button =.RIGHT)) {"
        );
        assert_eq!(closed("  } else if (a[i", " == b {"), " == b]) {");
        assert_eq!(closed("while (", "ready){"), "ready){");
        assert_eq!(closed("while (", "ready{"), "ready){");
        // The lines after the first are left as they are.
        assert_eq!(
            closed("for (const item of ite", "ms {\n  sum += item;\n}"),
            "ms) {\n  sum += item;\n}"
        );
    }

    #[test]
    fn whats_closed_already_or_isnt_a_condition_is_left_alone() {
        for (typed, suggestion) in [
            ("if (rl.IsMouseButto", "nDown(.RIGHT)) {"),
            ("if rl.IsMouseButto", "nDown(.RIGHT) {"),
            // Not a block after a condition: an argument that goes on over lines.
            ("const Data = types.model(", "{"),
            ("if (check(", "{"),
            ("if (items.some((item) =>", " {"),
            ("total = sum(a,", " b {"),
            // No block opened, a bracket in a string, and one closed that wasn't opened.
            ("if (a", " == b"),
            ("if (a == \"(\"", ") {"),
            ("if (a", ")) {"),
        ] {
            assert_eq!(closed(typed, suggestion), suggestion, "{typed}");
        }
    }
}
