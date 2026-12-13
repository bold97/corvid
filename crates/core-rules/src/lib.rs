//! Mail rules/filters for Corvid.
//!
//! The first version matches a case-insensitive substring in From, To/Cc, or Subject, and files
//! the message into a folder and/or adds flags. Rules are ordered; the first enabled match wins.
//! Evaluation happens once, when a message is imported, so a rule cannot act on its own output
//! (no loops). Regex, forwarding, deleting, and notifications are later milestones.

use corvid_core_mail::Address;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleField {
    From,
    /// Matches To and Cc.
    To,
    Subject,
}

impl RuleField {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::To => "to",
            Self::Subject => "subject",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "from" => Some(Self::From),
            "to" => Some(Self::To),
            "subject" => Some(Self::Subject),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: i64,
    /// `None` applies the rule to every account.
    pub account_id: Option<i64>,
    pub position: i64,
    pub enabled: bool,
    pub field: RuleField,
    pub value: String,
    pub move_to: Option<String>,
    pub mark_seen: bool,
    pub mark_flagged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleOutcome {
    pub matched_rule: Option<i64>,
    pub move_to: Option<String>,
    pub mark_seen: bool,
    pub mark_flagged: bool,
}

/// The fields a rule can see. Bodies are not matched yet: they can be large, and
/// `search_text` mixes headers with body content.
pub struct MessageView<'a> {
    pub account_id: i64,
    pub from: &'a [Address],
    pub to: &'a [Address],
    pub cc: &'a [Address],
    pub subject: &'a str,
}

/// Evaluate `rules` in order and return the first match's actions.
pub fn evaluate(rules: &[Rule], message: &MessageView<'_>) -> RuleOutcome {
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        if rule.account_id.is_some_and(|id| id != message.account_id) {
            continue;
        }
        let needle = rule.value.trim().to_lowercase();
        if needle.is_empty() {
            continue;
        }
        let matched = match rule.field {
            RuleField::From => addresses_match(message.from, &needle),
            RuleField::To => {
                addresses_match(message.to, &needle) || addresses_match(message.cc, &needle)
            }
            RuleField::Subject => message.subject.to_lowercase().contains(&needle),
        };
        if matched {
            return RuleOutcome {
                matched_rule: Some(rule.id),
                move_to: rule
                    .move_to
                    .clone()
                    .map(|name| name.trim().to_owned())
                    .filter(|name| !name.is_empty()),
                mark_seen: rule.mark_seen,
                mark_flagged: rule.mark_flagged,
            };
        }
    }
    RuleOutcome::default()
}

fn addresses_match(addresses: &[Address], needle: &str) -> bool {
    addresses.iter().any(|address| {
        let label = format!(
            "{} <{}>",
            address.name.as_deref().unwrap_or(""),
            address.email
        )
        .to_lowercase();
        label.contains(needle) || address.email.to_lowercase().contains(needle)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(name: &str, email: &str) -> Address {
        Address {
            name: Some(name.to_owned()),
            email: email.to_owned(),
        }
    }

    fn rule(id: i64, field: RuleField, value: &str) -> Rule {
        Rule {
            id,
            account_id: None,
            position: id,
            enabled: true,
            field,
            value: value.to_owned(),
            move_to: None,
            mark_seen: false,
            mark_flagged: false,
        }
    }

    fn message<'a>(
        from: &'a [Address],
        to: &'a [Address],
        cc: &'a [Address],
        subject: &'a str,
    ) -> MessageView<'a> {
        MessageView {
            account_id: 1,
            from,
            to,
            cc,
            subject,
        }
    }

    #[test]
    fn matches_a_subject_case_insensitively() {
        let from = [address("Alice", "alice@example.test")];
        let rules = [rule(1, RuleField::Subject, "INVOICE")];
        let outcome = evaluate(&rules, &message(&from, &[], &[], "Your invoice is ready"));
        assert_eq!(outcome.matched_rule, Some(1));
    }

    #[test]
    fn matches_from_and_to_cc() {
        let from = [address("Alice", "alice@example.test")];
        let to = [address("Bob", "bob@example.test")];
        let cc = [address("Carol", "carol@example.test")];
        let rules = [rule(1, RuleField::From, "alice@")];
        assert_eq!(
            evaluate(&rules, &message(&from, &to, &cc, "x")).matched_rule,
            Some(1)
        );

        let rules = [rule(2, RuleField::To, "carol")];
        assert_eq!(
            evaluate(&rules, &message(&from, &to, &cc, "x")).matched_rule,
            Some(2)
        );

        let rules = [rule(3, RuleField::To, "dave")];
        assert_eq!(
            evaluate(&rules, &message(&from, &to, &cc, "x")).matched_rule,
            None
        );
    }

    #[test]
    fn first_enabled_match_wins() {
        let from = [address("Alice", "alice@example.test")];
        let mut disabled = rule(1, RuleField::Subject, "hello");
        disabled.enabled = false;
        let mut first = rule(2, RuleField::Subject, "hello");
        first.move_to = Some("  Work  ".to_owned());
        first.mark_seen = true;
        let second = rule(3, RuleField::Subject, "hello");

        let outcome = evaluate(
            &[disabled, first, second],
            &message(&from, &[], &[], "Hello there"),
        );
        assert_eq!(outcome.matched_rule, Some(2));
        assert_eq!(outcome.move_to.as_deref(), Some("Work"));
        assert!(outcome.mark_seen);
        assert!(!outcome.mark_flagged);
    }

    #[test]
    fn ignores_other_accounts_and_empty_values() {
        let from = [address("Alice", "alice@example.test")];
        let mut other = rule(1, RuleField::Subject, "hello");
        other.account_id = Some(2);
        let empty = rule(2, RuleField::Subject, "   ");
        let outcome = evaluate(&[other, empty], &message(&from, &[], &[], "Hello there"));
        assert_eq!(outcome.matched_rule, None);
    }

    #[test]
    fn account_scoped_rule_matches_its_account() {
        let from = [address("Alice", "alice@example.test")];
        let mut scoped = rule(1, RuleField::Subject, "hello");
        scoped.account_id = Some(1);
        assert_eq!(
            evaluate(&[scoped], &message(&from, &[], &[], "Hello")).matched_rule,
            Some(1)
        );
    }
}
