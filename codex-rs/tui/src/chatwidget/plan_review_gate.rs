//! The implementation picker is a capability of one independently reviewed proposal.
//! The conversation cannot mint the capability or reply to a verification event.
use super::*;
use crate::plan_review::Finding;
use crate::plan_review::Receipt;
use crate::plan_review::ReviewOutcome;
use crate::plan_review::{self};
use codex_app_server_client::AppServerRequestHandle;
use tokio_util::task::AbortOnDropHandle;
use uuid::Uuid;

pub(super) const VIEW_ID: &str = "plan-implementation";
mod owner_history;

const MAX_REVISIONS: usize = 5;
pub(super) const MAX_METADATA_RECHECKS: usize = 5;
const PAGE_RECOVERY_PREFIX: &str = "Native Plan Page binding is pending.";
const PACKET_PREFIX: &str = "\nNative Socrates revision packet: ";
const CORRECTION_PREFIX: &str = "Revise this plan to address the independent Socrates findings.";

// This transcript record can only add review obligations. It never restores an approval.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
struct RevisionPacket {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cycle: Option<plan_review::ReviewCycle>,
    thread_id: ThreadId,
    page_id: Option<String>,
    prior: Vec<Finding>,
    open_ids: Vec<String>,
    rejected_digests: Vec<String>,
}

/// Transcript display may strip prompt context. Preserve a native delegation's
/// envelope so its displayed suggestion never acquires direct owner authority.
pub(super) fn page_scope_text<'a>(items: &'a [UserInput], displayed: &'a str) -> &'a str {
    if let [UserInput::Text { text, .. }] = items
        && super::realtime::realtime_delegation_text(text).is_some()
    {
        text
    } else {
        displayed
    }
}

fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A restriction applies to its own action. In “review without creating a Page”
/// the object of “without” is Page creation, not the earlier review.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExternalRestriction {
    None,
    ReviewOnly,
    ReviewAndStorage,
}

fn external_restriction(text: &str) -> ExternalRestriction {
    let mut scope = ExternalRestriction::None;
    for sentence in text.split(['.', '!', '?', ';', ',', '\n']) {
        let normalized = words(sentence);
        for clause in normalized.split(" but ") {
            let clause = clause.strip_suffix(" please").unwrap_or(clause);
            if !restricts_external_clause(clause) {
                continue;
            }
            // Only an unambiguous reviewer instruction leaves the separate Page-write grant intact.
            // Broader or combined privacy restrictions keep the existing conservative write hold.
            static REVIEWER_ONLY: std::sync::LazyLock<Option<regex_lite::Regex>> =
                std::sync::LazyLock::new(|| {
                    regex_lite::Regex::new(
                    r"^(?:please )?(?:(?:do not|don t|never|avoid|skip|no|refuse|refrain from) (?:(?:use|using|consult|consulting|contact|contacting|the) )?(?:(?:socrates|claude|cursor|grok)(?: review)?|(?:external |independent )?review(?:er|ers)?)|(?:do not|don t|never) (?:send|submit|share) (?:it|(?:the|this|my|our) (?:plan|page|proposal|draft)) (?:to|with) (?:socrates|claude|cursor|grok|the (?:external |independent )?reviewer))$"
                ).ok()
                });
            let provider_only = REVIEWER_ONLY
                .as_ref()
                .is_some_and(|pattern| pattern.is_match(clause));
            if !provider_only {
                return ExternalRestriction::ReviewAndStorage;
            }
            scope = ExternalRestriction::ReviewOnly;
        }
    }
    scope
}

/// A named audience or destination is a constraint on the reviewer's capability.
/// Its spelling cannot establish that a remote reviewer belongs to that audience.
/// Recognize the operation on the draft, then allow only an expressly understood
/// handling scope. No dictionary of companies, places or recipient names is involved.
fn unresolved_draft_handling(clause: &str) -> bool {
    if permits_external_review(clause)
        || matches!(clause, "save the plan to pages" | "you may save to pages")
    {
        return false;
    }
    static UNSCOPED: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"^(?:(?:(?:strictly |entirely )?(?:local|offline|private|confidential|internal)(?: (?:only|plan|review|draft|document))?)|(?:no|zero|never|without) (?:uploads?|downloads?|distribution|transfers?|transmissions?|publication|sharing|disclosures?)(?: at all)?)$").ok()
        },
    );
    if UNSCOPED.as_ref().is_none_or(|p| p.is_match(clause)) {
        return true;
    }
    static MATERIAL: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"\b(?:draft|proposal|document|page|material|content|conversation|information|details|(?:my|our|the|this|that) (?:[a-z]+ ){0,2}(?:plan|review)|it|everything|nothing)\b|\b(?:send|share|move|save|store|keep|copy|upload|release|publish|review|process|handle) this\b|\bthis(?:$| (?:must|may|can|should|shall|stays|remains|is |to |from |with |inside |outside |beyond ))").ok()
        },
    );
    static CAPABILITY: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            let transfer = r"(?:leav(?:e|es|ing)|exit(?:s|ing)?|cross(?:es|ing)?|escap(?:e|es|ing)|circulat(?:e|es|ed|ing)|travel(?:s|ling)?|mov(?:e|es|ed|ing)|reach(?:es|ing)?|send|sent|share[ds]?|sharing|forward(?:ed|ing)?|pass(?:ed|ing)?|disclos(?:e|ed|ing)|distribut(?:e|ed|ing)|transmit(?:ted)?|transfer(?:red)?|release(?:d)?|releasing|expos(?:e|ed|ing)|hand(?:ed)? over)";
            let audience = r"(?:audiences?|recipients?|distribution|circulation|disclosure|access(?:ible|ibility)?|visib(?:le|ility)|available|viewable|readable|eyes|entitled|authorized|permitted|privy)";
            let read = r"(?:read|reads|reading|see|sees|seeing|inspect(?:s|ing)?|consult(?:ed|ing)?|view(?:ed|ing)?|receive[ds]?|receiving|review(?:ed|ing)?)";
            let limit = r"(?:only|solely|exclusively|alone|nobody|no one|no other|none|never|no|not|cannot|can t|mustn t|must not|except|unless|restrict(?:ed)?|limit(?:ed)?|confine[ds]?|reserve[ds]?|bound(?:ed)?|remain[s]?|stay[s]?|belong[s]?|inside|outside|beyond|within)";
            regex_lite::Regex::new(&format!(
            r"\b(?:{transfer}|{audience})\b|\b(?:save|saving|store|storing|copy|copying)\b.*\b(?:anywhere|elsewhere|outside|beyond)\b|\b{limit}\b.*\b{read}\b|\b{read}\b.*\b{limit}\b|\b(?:get|give|grant|let|allow|permit)\b.*\b(?:access|view|read|see|receive|out of|only|alone)\b|\b(?:for|by|to|among) .+ (?:alone|only|exclusively)\b|\b(?:past|beyond|outside|out of)\b|\b(?:keep|kept|leave|stay[s]?|remain[s]?|belong[s]?|meant|intended|reserved|confined|limited|restricted)\b.*\b(?:in|to|for|inside|within|among|between|with|on|out|off|away|outside|beyond|under)\b"
        )).ok()
        },
    );
    static POLICY: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            // Unknown predicates in an explicit rule about this material hold as well.
            // In comparison, “the plan must describe X” governs its contents.
            let subject = r"(?:(?:my|our|the|this|that) (?:[a-z]+ ){0,2}(?:plan|draft|proposal|document|page|review)|this|it)";
            regex_lite::Regex::new(&format!(r"\b{subject} (?:must|may|might|shall|can|cannot|can t|should|is to|is not to|is only|is exclusively|is strictly|is solely) (.+)$")).ok()
        },
    );
    static CONTENT: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"^(?:(?:never|not|only|also|explicitly|clearly|still) )*(?:include|exclude|cover|address|contain|describe|explain|compare|identify|define|record|document|outline|list|mention|omit|account for|prioritize|specify|use markdown|be (?:concise|short|brief|detailed|clear|complete|numbered|actionable|testable))\b").ok()
        },
    );
    static LOCAL_EDIT: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"^(?:please )?(?:(?:read|review|inspect) (?:the|this|my|our) (?:existing )?(?:plan |saved )?(?:page|plan|draft|proposal)(?: read only)?|use socrates to review (?:the|this) (?:page|plan) without creating a (?:new )?(?:plan )?page(?: in the cloud)?|(?:move|keep) (?:the |this )?(?:section|heading|paragraph|bullet|step|test) .+ (?:above|below|before|after|in) .+)$").ok()
        },
    );
    // A request to edit the document's contents is independent of its recipients.
    // Scope such an exception to one conjunct; a second handling instruction still holds.
    static EDIT_CONTENT: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"^(?:(?:add|include|describe|explain|document|outline|list|cover|summarize|mention|remove) .+ (?:in|to|from) (?:this|the|my|our) (?:draft|page|plan|proposal)|(?:update|revise|edit) (?:the|this|my|our) (?:draft|page|plan|proposal) (?:to (?:describe|include|explain|cover|document|list|compare|outline)|with a section (?:on|about)) .+)$").ok()
        },
    );
    let intro = clause.strip_prefix("please ").unwrap_or(clause);
    let actual = intro.strip_prefix("plan ").unwrap_or(intro);
    if MATERIAL.as_ref().is_some_and(|p| !p.is_match(actual)) {
        return false;
    }
    if LOCAL_EDIT.as_ref().is_some_and(|p| p.is_match(clause))
        || (!intro.contains(" and ") && EDIT_CONTENT.as_ref().is_some_and(|p| p.is_match(intro)))
    {
        return false;
    }
    let (Some(policy), Some(content), Some(capability)) =
        (POLICY.as_ref(), CONTENT.as_ref(), CAPABILITY.as_ref())
    else {
        return true;
    };
    if let Some(action) = policy.captures(actual).and_then(|c| c.get(1)) {
        let action = action.as_str();
        if !content.is_match(action) {
            return true;
        }
        // “List the risks and assumptions” is editorial. A separate handling
        // constraint in the same sentence still governs the review.
        return [" and ", " without ", " while ", " provided ", " then "]
            .iter()
            .any(|join| {
                action
                    .split(join)
                    .skip(1)
                    .any(|part| !content.is_match(part) && capability.is_match(part))
            });
    }
    capability.is_match(actual)
}

fn restricts_external_clause(clause: &str) -> bool {
    // Require a handling instruction or a classification of this material. An
    // adjective in the feature being planned (e.g. “an offline editor”) is not consent.
    static HANDLING: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            let material = r"(?:(?:(?:this|that|my|our|the) (?:[a-z]+ ){0,2})?(?:plan|proposal|page|draft|content|material|document|information|conversation|chat|details|work)|it|this|that|everything)";
            let private = r"(?:(?:strictly |entirely |completely )?(?:private|privately|confidential|confidentially|internal|restricted|secret|offline|local|in house|in chat|in this chat|on this device|between us|in confidence|with confidentiality|to yourself|to ourselves)|for (?:my|our|your) eyes only)";
            let direction = format!(
                r"\b(?:keep|treat|handle|classify|mark|regard|leave|consider) (?:all of )?{material} (?:as )?{private}\b"
            );
            let classification = format!(
                r"\b{material} (?:is |must (?:be |remain |stay |be kept )|should (?:be |remain |stay )|stays |remains ){private}\b"
            );
            let privacy = r"\b(?:respect|preserve|maintain|ensure|honor|honour|protect) (?:the |its |my |our |this plan s )?(?:privacy|confidentiality)\b";
            regex_lite::Regex::new(&format!("{direction}|{classification}|{privacy}")).ok()
        },
    );
    // A user can confine this review to a place without using a negated verb.
    // Follow the subject and destination, including a boundary on all data leaving the device.
    static BOUNDARY: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            let material = r"(?:(?:this|that|the|my|our) (?:plan|page|draft|document|proposal|conversation|content)|this|that|it|everything)";
            let local = r"(?:locally|offline|here|(?:on|within|inside) (?:this|my|our|the) (?:machine|device|computer|laptop|macbook|mac|network)|in (?:this|our|the) (?:chat|conversation|session))";
            let outside = r"(?:off|away from|out of) (?:the |any )?(?:internet|web|cloud|network|external services|remote services)";
            let limit = r"(?:only |solely |exclusively |just )?";
            let verb = r"(?:keep|leave|review|assess|process|handle|work on|discuss|analy[sz]e)";
            let direction = format!(r"\b{limit}{verb} {material} {limit}(?:{local}|{outside})\b");
            let state = format!(
                r"\b{material} (?:is |must |should |will )?(?:stay|stays|remain|remains|be kept|be reviewed|be handled|be processed) {limit}(?:{local}|{outside})\b"
            );
            let transfer = r"\b(?:nothing|no (?:data|information|content|material|drafts?)) (?:may |can |should |will |must )?(?:ever )?(?:leaves?|goes? (?:out of|outside)|gets? (?:sent|shared) outside) (?:this|my|our|the) (?:machine|device|computer|laptop|mac|chat|session|network)\b";
            regex_lite::Regex::new(&format!("{direction}|{state}|{transfer}")).ok()
        },
    );
    if unresolved_draft_handling(clause)
        || BOUNDARY.as_ref().is_none_or(|p| p.is_match(clause))
        || HANDLING
            .as_ref()
            .is_none_or(|pattern| pattern.is_match(clause))
        || matches!(
            clause,
            "offline" | "private" | "confidential" | "between us" | "do not distribute"
        )
        || [
            "for internal use only",
            "eyes only",
            "stay in chat",
            "only in this chat",
            "on device only",
            "local only",
            "chat only",
        ]
        .iter()
        .any(|scope| clause == *scope || clause.ends_with(&format!(" {scope}")))
    {
        return true;
    }

    // Restrictions on a product's resources do not change the owner’s existing grant
    // to review its design. A request about this material, a reviewer or the planner
    // itself still takes priority, even inside a larger product brief.
    if product_access_requirement(clause) {
        return false;
    }
    let tokens: Vec<_> = clause.split_whitespace().collect();
    for (index, word) in tokens.iter().copied().enumerate() {
        let denies = matches!(
            word,
            "no" | "zero"
                | "not"
                | "never"
                | "without"
                | "avoid"
                | "skip"
                | "stop"
                | "disable"
                | "forbid"
                | "prevent"
                | "refrain"
                | "refuse"
                | "decline"
                | "prohibit"
                | "disallow"
                | "deny"
                | "withhold"
                | "withdraw"
                | "revoke"
                | "exclude"
                | "block"
                | "ban"
                | "veto"
                | "reject"
                | "oppose"
                | "suspend"
                | "halt"
        ) || (word == "object" && tokens.get(index + 1) == Some(&"to"))
            || (word == "opt" && tokens.get(index + 1) == Some(&"out"))
            || (word == "t"
                && index > 0
                && matches!(
                    tokens[index - 1],
                    "don" | "can" | "won" | "isn" | "shouldn" | "mustn"
                ));
        let before = &tokens[..index];
        if denies {
            let after = &tokens[index + 1..];
            // A product being designed may need to work without a network. A directive
            // restricting the agent's own network access still blocks both external calls.
            let product_capability = word == "without" && describes_product_operation(before);
            let page_creation = matches!(after, ["create" | "creating" | "make" | "making", "a", "page", ..] | ["create" | "creating" | "make" | "making", "a", "new", "page", ..])
                // A second action can carry a separate restriction.
                && !after.iter().any(|w| matches!(*w, "and" | "or" | "then"));
            let network_access =
                has_external_destination(after) && !product_capability && !page_creation;
            if network_access
                || external_review_action(after)
                || matches!(after, ["page" | "pages" | "cloud" | "online" | "remote"])
                || after.starts_with(&["use", "pages"])
                || after.starts_with(&["access", "pages"])
                || ((after
                    .iter()
                    .any(|s| matches!(*s, "permitted" | "allowed" | "authorized"))
                    || matches!(
                        after,
                        [
                            "be",
                            "used"
                                | "consulted"
                                | "contacted"
                                | "involved"
                                | "invoked"
                                | "included"
                                | "given",
                            ..
                        ]
                    ))
                    && (external_review_action(before) || has_external_destination(before)))
            {
                return true;
            }
        }
        if (matches!(
            word,
            "prohibited"
                | "forbidden"
                | "disallowed"
                | "denied"
                | "revoked"
                | "disabled"
                | "banned"
                | "unavailable"
                | "unauthorized"
        ) || (word == "off" && tokens.get(index + 1) == Some(&"limits")))
            && external_review_action(before)
        {
            return true;
        }
    }
    false
}

fn product_access_requirement(clause: &str) -> bool {
    static PLANNING_SUBJECT: std::sync::LazyLock<Option<regex_lite::Regex>> =
        std::sync::LazyLock::new(|| {
            regex_lite::Regex::new(r"\b(?:you|your|my agent|the agent|our agent|socrates|claude|cursor|grok|reviewers?|(?:my|our|that|this|the) (?:saved |revised |current )?(?:plan|page|draft|proposal|document|conversation|chat|review|task|request|session|machine|laptop|device)|(?:send|share|upload|publish|review|post|keep|see|seeing|view|viewing|receive|receiving) (?:this|it)|external review|the internet|nothing leaves)\b").ok()
        });
    static PRODUCT_SCOPE: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            let resource = r"(?:public|external|remote|network|internet|cloud|web|online)";
            let operation = r"(?:access|users?|traffic|requests?|calls?|connections?|clients?|endpoints?|sharing|uploads?)";
            // A design/implementation instruction, a concrete target, or a named execution
            // path identifies which system owns the restriction.
            let design = format!(
                r"^(?:please )?plan how to (?:disable|prevent|restrict|block|deny|enable) {resource} {operation}(?: (?:to|from|for|in|on|at) .+)?$"
            );
            let product = r"(?:staging|production|prod|the hot path|the critical path|(?:(?:the|our|a|an) )?(?:(?:staging|production|web|database|api|backend|frontend) )?(?:bucket|api|service|client|server|app|application|cluster|database|container|system|endpoint|worker|browser|feature))";
            let target = format!(
                r"\b{resource} {operation} (?:to|from|for|in|on|at|when|during) {product}\b"
            );
            let actors = format!(
                r"\b(?:prevent|block|deny|exclude|disallow) (?:public|external|remote) (?:users|clients|accounts|requests) from (?:accessing|connecting to|modifying|reading|viewing|writing to) {product}\b"
            );
            let subject = format!(
                r"\b(?:app|product|client|system|editor|service|bucket|server|feature|workflow|implementation) (?:must|should|will|shall|can|cannot|needs to)\b.*\b{resource}\b"
            );
            regex_lite::Regex::new(&format!("{design}|{target}|{actors}|{subject}")).ok()
        },
    );
    PLANNING_SUBJECT
        .as_ref()
        .is_some_and(|p| !p.is_match(clause))
        && PRODUCT_SCOPE.as_ref().is_some_and(|p| p.is_match(clause))
}

/// Recognize a product specification such as “an editor that must work without network access”.
/// A direction to the planner itself (“you must work without network access”) remains a refusal.
fn describes_product_operation(before: &[&str]) -> bool {
    let Some((verb, subject)) = before.split_last() else {
        return false;
    };
    if !matches!(
        *verb,
        "work" | "works" | "operate" | "operates" | "run" | "runs" | "function" | "functions"
    ) {
        return false;
    }
    let subject = match subject {
        [
            subject @ ..,
            "must" | "should" | "can" | "could" | "would" | "will",
        ]
        | [subject @ .., "needs" | "has", "to"] => subject,
        subject => subject,
    };
    let subject = subject
        .strip_suffix(&["that"])
        .or_else(|| subject.strip_suffix(&["which"]))
        .unwrap_or(subject);
    if let Some((noun, modifiers)) = subject.split_last() {
        return !matches!(
            *noun,
            "you"
                | "we"
                | "i"
                | "it"
                | "this"
                | "agent"
                | "agents"
                | "assistant"
                | "review"
                | "reviewer"
                | "socrates"
                | "claude"
                | "grok"
                | "codex"
                | "cursor"
                | "plan"
        ) && modifiers
            .iter()
            .any(|word| matches!(*word, "an" | "a" | "the" | "our" | "my" | "this"));
    }
    false
}

fn has_external_destination(words: &[&str]) -> bool {
    words.iter().any(|word| {
        matches!(
            *word,
            "public"
                | "publicly"
                | "internet"
                | "web"
                | "offsite"
                | "online"
                | "network"
                | "cloud"
                | "remote"
                | "external"
        )
    })
}

fn external_review_action(words: &[&str]) -> bool {
    // A destination applies to handling this material. A request to review
    // without creating another cloud Page still authorizes the existing review.
    let handling = words.iter().any(|word| {
        matches!(
            *word,
            "put"
                | "post"
                | "make"
                | "place"
                | "store"
                | "copy"
                | "move"
                | "leave"
                | "keep"
                | "go"
                | "host"
        )
    });
    if has_external_destination(words) && (words.len() == 1 || handling) {
        return true;
    }
    words.iter().any(|word| {
        matches!(
            *word,
            "socrates"
                | "claude"
                | "grok"
                | "cursor"
                | "review"
                | "reviewer"
                | "reviewers"
                | "providers"
                | "send"
                | "sending"
                | "share"
                | "sharing"
                | "upload"
                | "uploading"
                | "transmit"
                | "transfer"
                | "disclose"
                | "disclosure"
                | "forward"
                | "forwarding"
                | "distribute"
                | "publish"
                | "export"
                | "externally"
                | "outside"
                | "anyone"
                | "consent"
                | "permission"
        )
    }) || words.windows(2).any(|pair| {
        matches!(
            pair,
            ["third", "party" | "parties"]
                | [
                    "external" | "remote" | "cloud",
                    "access" | "processing" | "tools" | "providers" | "services"
                ]
        )
    })
}

/// Restoring a revoked review requires an affirmative instruction about this review.
fn permits_external_review(normalized: &str) -> bool {
    // Only a directly affirmative instruction can release an earlier privacy hold.
    // Quoted examples, questions, conditionals and discussions of a product’s own
    // review workflow cannot become authorization after normalization.
    static GRANT: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(|| {
        let material =
            r"(?:this|the|my|our) (?:saved |revised |current )?(?:page|plan|draft|proposal)";
        let reviewer = r"(?:socrates|the (?:independent|external) reviewer)";
        let directive = r"(?:please )?(?:you (?:may|can) )?";
        let submit = format!(r"{directive}(?:send|submit|share) {material} (?:to|with) {reviewer}");
        let review = format!(
            r"{directive}(?:use {reviewer} to |have {reviewer} |let {reviewer} )(?:review|recheck|assess) {material}"
        );
        let named = format!(
            r"{reviewer} (?:may|can|is authorized to) (?:review|assess|recheck) {material}"
        );
        let passive =
            format!(r"{material} (?:may|can) be (?:reviewed|assessed|rechecked) by {reviewer}");
        let consent = format!(
            r"i (?:authorize|approve|permit|consent to) (?:external review of {material}|(?:sending|submitting) {material} to {reviewer}|{reviewer} (?:reviewing|rechecking) {material})"
        );
        regex_lite::Regex::new(&format!(r"^(?:{submit}|{review}|{consent}|{named}|{passive}|you (?:may|can) use external review)(?: now| again)?(?: without creating a (?:new )?(?:plan )?page)?$")).ok()
    });
    GRANT.as_ref().is_some_and(|p| p.is_match(normalized))
}

fn requests_new_page(text: &str) -> bool {
    static CREATE: std::sync::LazyLock<Option<regex_lite::Regex>> = std::sync::LazyLock::new(
        || {
            regex_lite::Regex::new(r"\b(?:(?:create|start) (?:me )?(?:(?:a|the) )?|make (?:me )?(?:a |another |the new ))(?:new )?(?:private )?(?:plan )?page\b").ok()
        },
    );
    let Some(pattern) = CREATE.as_ref() else {
        return false;
    };
    text.split(['.', '!', '?', ';', ',', '\n']).any(|sentence| {
        words(sentence).split(" but ").any(|clause| {
            pattern.find_iter(clause).any(|matched| {
                let prefix = &clause[..matched.start()];
                // A negated create verb cannot replace an already designated Page.
                // This includes "Do not make the Page public" and "Don't create a new Page".
                !prefix.split_whitespace().any(|w| {
                    matches!(
                        w,
                        "not" | "never" | "no" | "without" | "avoid" | "skip" | "prevent" | "t"
                    )
                })
            })
        })
    })
}

fn generic_page_creation(text: &str) -> bool {
    let normalized = words(text);
    let request = normalized.strip_prefix("please ").unwrap_or(&normalized);
    let (action, purpose) = request
        .split_once(" for ")
        .map_or((request, None), |(action, purpose)| (action, Some(purpose)));
    let plain_action = matches!(
        action,
        "create a plan page" | "create a new plan page" | "make a plan page" | "create a page"
    );
    plain_action
        && purpose.is_none_or(|purpose| {
            let body = text.trim().trim_end_matches(['.', '!']);
            !body.contains([
                '.', '!', '?', ',', ';', '\n', '“', '”', '‘', '’', '"', ':', '/',
            ]) && !has_title_reference(text)
                && Target::from_ids(text).is_none()
                && !purpose.is_empty()
                && !purpose.split_whitespace().any(|word| {
                    matches!(
                        word,
                        "page"
                            | "pages"
                            | "or"
                            | "but"
                            | "except"
                            | "instead"
                            | "another"
                            | "not"
                            | "never"
                            | "named"
                            | "titled"
                            | "called"
                            | "create"
                            | "make"
                            | "use"
                    )
                })
        })
}

/// A Page read is a candidate only when its complete title is what the owner named.
/// Unquoted prose without an explicit title delimiter cannot securely identify a Page.
fn requested_title(request: &str) -> Option<String> {
    requested_title_range(request).map(|span| request[span].trim().to_owned())
}

fn requested_title_range(request: &str) -> Option<std::ops::Range<usize>> {
    static UNQUOTED: std::sync::LazyLock<Option<regex_lite::Regex>> =
        std::sync::LazyLock::new(|| {
            regex_lite::Regex::new(
                r#"(?i)\bpage\s+(?:titled|named|called)\s+([^"“‘'\n.,;!?]+)[.!?]?\s*$"#,
            )
            .ok()
        });
    let mut span = None;
    let mut chars = request.char_indices().peekable();
    while let Some((start, opener)) = chars.next() {
        let closer = match opener {
            '"' | '\'' => opener,
            '“' => '”',
            '‘' => '’',
            '”' => return None,
            _ => continue,
        };
        let intra_word = |offset: usize, next: Option<char>| {
            request[..offset]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                && next.is_some_and(char::is_alphanumeric)
        };
        if opener == '\'' && intra_word(start, chars.peek().map(|(_, ch)| *ch)) {
            continue;
        }
        // Two quoted alternatives, or an unterminated title, are unresolved.
        if span.is_some() {
            return None;
        }
        let end = loop {
            let (offset, ch) = chars.next()?;
            if ch == closer
                && (!(ch == '\'' || ch == '’')
                    || !intra_word(offset, chars.peek().map(|(_, c)| *c)))
            {
                break offset;
            }
        };
        span = Some((
            start,
            start + opener.len_utf8(),
            end,
            end + closer.len_utf8(),
        ));
    }
    if let Some((start, title_start, title_end, end)) = span {
        let prefix = words(&request[..start]);
        let suffix = words(&request[end..]);
        let title = request[title_start..title_end].trim();
        let designated = ["page", "page titled", "page named", "page called"]
            .iter()
            .any(|phrase| prefix == *phrase || prefix.ends_with(&format!(" {phrase}")))
            || ["page", "plan page"]
                .iter()
                .any(|phrase| suffix == *phrase || suffix.starts_with(&format!("{phrase} ")));
        return (designated && !title.is_empty()).then_some(title_start..title_end);
    }
    UNQUOTED
        .as_ref()?
        .captures(request)?
        .get(1)
        .map(|m| m.start()..m.end())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Target {
    #[default]
    Standalone,
    NeedsPage,
    Named(String),
    Ambiguous,
}

fn valid_page(id: &str) -> bool {
    id.strip_prefix("page_")
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn has_title_reference(text: &str) -> bool {
    // Require a title delimiter adjacent to “Page”. Apostrophes in ordinary prose
    // and quotations about a section inside a Page are unrelated to its identity.
    // The second alternative also catches a real but ambiguous pair of quoted titles.
    static DESIGNATOR: std::sync::LazyLock<Option<regex_lite::Regex>> =
        std::sync::LazyLock::new(|| {
            regex_lite::Regex::new(
                r#"(?i)\bpage\s+(?:titled\b|called\b|named\b|["“‘'])|["”’']\s+(?:plan\s+)?page\b"#,
            )
            .ok()
        });
    DESIGNATOR.as_ref().is_none_or(|p| p.is_match(text))
}

impl Target {
    fn from_ids(text: &str) -> Option<Self> {
        let mut ids = text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|word| word.starts_with("page_"));
        if let Some(first) = ids.next() {
            return Some(if !valid_page(first) || ids.any(|id| id != first) {
                Self::Ambiguous
            } else {
                Self::Named(first.to_owned())
            });
        }
        None
    }

    fn from_text(text: &str) -> Option<Self> {
        let by_id = Self::from_ids(text);
        let normalized = words(text);
        let action = normalized.strip_prefix("please ").unwrap_or(&normalized);
        // A referenced ID is not the identity of a Page that has yet to be created.
        if by_id.is_some()
            && ["create ", "make ", "start "]
                .iter()
                .any(|prefix| action.starts_with(prefix))
            && requests_new_page(text)
        {
            return Some(Self::Ambiguous);
        }
        // With both a title and an ID, wait until Pages corroborates both designators.
        if by_id == Some(Self::Ambiguous) {
            return by_id;
        }
        if has_title_reference(text) {
            return Some(Self::NeedsPage);
        }
        if by_id.is_some() {
            return by_id;
        }
        if generic_page_creation(text) || requested_title(text).is_some() {
            return Some(Self::NeedsPage);
        }
        let lower = text.to_ascii_lowercase();
        [
            "chatgpt.com/space/",
            "plan page",
            "page titled",
            "page named",
            "page called",
            "the page",
            "this page",
            "named page",
            "a page in chatgpt",
            "a chatgpt page",
            "a page in pages",
            "pages connector",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        .then_some(Self::NeedsPage)
    }

    fn page(&self) -> Option<&str> {
        if let Self::Named(id) = self {
            Some(id)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Current,
    Fresh,
}

#[derive(Debug)]
pub(crate) enum Event {
    Start(Uuid),
    OwnerScopeChecked(Uuid, Result<Box<OwnerHistory>, String>),
    AncestryChecked(Uuid, Result<(), String>),
    Reviewed(Uuid, Result<ReviewOutcome, String>),
    Poll(Uuid),
    Select(Uuid, Choice),
    Checked(Uuid, Check, Result<(), String>),
    MetadataAdvanced(Uuid, Check),
}

impl Event {
    fn candidate_id(&self) -> Uuid {
        match self {
            Self::Start(id)
            | Self::OwnerScopeChecked(id, _)
            | Self::AncestryChecked(id, _)
            | Self::Reviewed(id, _)
            | Self::Poll(id)
            | Self::Select(id, _)
            | Self::Checked(id, _, _)
            | Self::MetadataAdvanced(id, _) => *id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Display,
    Visible,
    Accept(Choice),
}

#[derive(Debug)]
pub(crate) enum Work {
    ReadOwnerScope {
        id: Uuid,
        thread: ThreadId,
        turn: String,
    },
    VerifyAncestry {
        id: Uuid,
        thread: ThreadId,
        parent: ThreadId,
        origins: Vec<ThreadId>,
    },
    Review {
        id: Uuid,
        thread: ThreadId,
        page: Option<String>,
        text: String,
        prior: Vec<Finding>,
    },
    Check {
        id: Uuid,
        kind: Check,
        receipt: Receipt,
    },
    ImplementFresh(String),
}

#[derive(Debug)]
enum Stage {
    AwaitingOwnerScope,
    ReadingOwnerScope,
    Queued,
    VerifyingAncestry,
    Reviewing,
    Checking(Receipt, Check),
    WaitingForDisplay(Receipt),
    Visible(Receipt),
}

#[derive(Debug)]
struct Candidate {
    id: Uuid,
    thread: ThreadId,
    turn: String,
    text: String,
    stage: Stage,
    metadata_rechecks: usize,
    pending_choice: Option<Choice>,
    task: Option<AbortOnDropHandle<()>>,
}

#[derive(Debug, Default)]
struct PriorReview {
    pending_packets: Vec<RevisionPacket>,
    findings: Vec<Finding>,
    rejected: Vec<String>,
    incomplete: bool,
    revisions: usize,
}

/// Only restrictions travel to a fresh implementation thread. Review authority,
/// receipts, Page bindings and open choices belong to their original thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlanPageRestrictions {
    pub(crate) no_external_review: bool,
    pub(crate) no_writes: bool,
    pub(crate) no_creation: bool,
}

impl PlanPageRestrictions {
    // The local history reader and live input must apply the same grants and restrictions.
    fn observe_owner_scope(&mut self, text: &str, normalized: &str) -> bool {
        // A delimited Page title is data. Classify the surrounding directions, including
        // any real restrictions after the title. Grants still require the original text.
        let mut directions = std::borrow::Cow::Borrowed(text);
        if let Some(span) = requested_title_range(text)
            && text[..span.start].ends_with(['"', '\'', '“', '‘'])
        {
            directions.to_mut().replace_range(span, "title");
        }
        let normalized_directions = words(&directions);
        let restriction = external_restriction(&directions);
        if restriction != ExternalRestriction::None {
            self.no_external_review = true;
        } else if !text.contains(['?', '"', '\'', '“', '”', '‘', '’', '\n', ';'])
            && permits_external_review(normalized)
        {
            self.no_external_review = false;
        }
        let prohibits_creation = [
            "no new page",
            "no page creation",
            "without creating a page",
            "without creating a new page",
            "without creating a plan page",
            "without creating a new plan page",
            "don t create a page",
            "do not create a page",
            "don t create a new page",
            "do not create a new page",
            "don t create a plan page",
            "do not create a plan page",
        ]
        .iter()
        .any(|phrase| normalized_directions.contains(phrase));
        let permits_creation =
            normalized == "you may create a plan page" || generic_page_creation(text);
        if prohibits_creation {
            self.no_creation = true;
        } else if permits_creation {
            self.no_creation = false;
        }
        let prohibits_writes = [
            "read only",
            "no page edits",
            "without saving",
            "without updating the page",
            "don t save",
            "do not save",
            "never save",
            "don t publish",
            "do not publish",
            "don t write to pages",
            "do not write to pages",
            "don t update the page",
            "do not update the page",
        ]
        .iter()
        .any(|phrase| normalized_directions.contains(phrase));
        if prohibits_writes || restriction == ExternalRestriction::ReviewAndStorage {
            self.no_writes = true;
        } else if permits_creation
            || ["you may save to pages", "save the plan to pages"].contains(&normalized)
        {
            self.no_writes = false;
        }
        prohibits_creation
    }

    fn add_restrictions(&mut self, other: Self) {
        self.no_external_review |= other.no_external_review;
        self.no_writes |= other.no_writes;
        self.no_creation |= other.no_creation;
    }

    pub(crate) fn carry_in_handoff(self, prompt: &mut String) {
        // Keep scope in the new thread's own history so normal replay restores it.
        // Each sentence can only restrict one operation.
        if self.no_external_review {
            prompt.push_str("\nNo Socrates review.");
        }
        if self.no_writes {
            prompt.push_str("\nKeep Plan Pages read-only.");
        }
        if self.no_creation {
            prompt.push_str("\nDo not create a new Page.");
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Gate {
    needs_owner_history: bool,
    cycle: Option<plan_review::ReviewCycle>,
    pub(super) live_plan_turn: Option<String>,
    candidate: Option<Candidate>,
    history: OwnerHistory,
}

/// Replay may restore owner choices and review obligations. Approval receipts,
/// running jobs and visible picker state are deliberately absent from this type.
#[derive(Debug, Default)]
pub(crate) struct OwnerHistory {
    pending_packets: Vec<RevisionPacket>,
    target: Target,
    rejected: Vec<String>,
    by_page: std::collections::BTreeMap<String, PriorReview>,
    title_request: Option<String>,
    binding_turn: Option<String>,
    creation_key: Option<String>,
    incomplete_prior: bool,
    page_recovery_attempted: bool,
    limits: PlanPageRestrictions,
    explicit: bool,
    prior: Vec<Finding>,
    revisions: usize,
}

#[cfg(test)]
impl Gate {
    pub(super) fn running_task(&self) -> Option<tokio::task::AbortHandle> {
        Some(self.candidate.as_ref()?.task.as_ref()?.abort_handle())
    }
}

impl ChatWidget {
    pub(crate) fn require_plan_owner_history(&mut self) {
        if self.native_plan_pages == crate::app_server_session::NativePlanPages::VerifiedLocal {
            self.invalidate_plan_review();
        }
        self.plan_review_gate.needs_owner_history = true;
    }

    pub(crate) fn plan_page_restrictions(&self) -> PlanPageRestrictions {
        self.plan_review_gate.history.limits
    }

    pub(crate) fn inherit_plan_page_restrictions(&mut self, limits: PlanPageRestrictions) {
        self.plan_review_gate
            .history
            .limits
            .add_restrictions(limits);
    }

    pub(crate) fn invalidate_plan_review(&mut self) {
        self.plan_review_gate.candidate = None;
        self.bottom_pane.dismiss_view_by_id(VIEW_ID);
        if matches!(self.pending_notification, Some(Notification::PlanModePrompt { ref title }) if title == PLAN_IMPLEMENTATION_TITLE)
        {
            self.pending_notification = None;
        }
    }

    pub(super) fn observe_plan_user_text(&mut self, text: &str, turn: Option<&str>) {
        if self.native_plan_pages == crate::app_server_session::NativePlanPages::VerifiedLocal {
            self.invalidate_plan_review();
            let thread = self.thread_id();
            self.plan_review_gate
                .history
                .observe_user(text, turn, thread, self.forked_from);
        }
    }

    pub(super) fn observe_plan_page_tool(&mut self, item: &ThreadItemPayload, turn: &str) {
        if self.native_plan_pages == crate::app_server_session::NativePlanPages::VerifiedLocal {
            let history = &mut self.plan_review_gate.history;
            let prior = history.target.clone();
            history.observe_page_tool(item, turn);
            if prior != history.target {
                self.invalidate_plan_review();
            }
        }
    }
}

impl OwnerHistory {
    fn set_review_target(&mut self, target: Target) {
        if self.target != target {
            if let Some(page) = self.target.page() {
                self.by_page.insert(
                    page.to_owned(),
                    PriorReview {
                        pending_packets: std::mem::take(&mut self.pending_packets),
                        findings: std::mem::take(&mut self.prior),
                        rejected: std::mem::take(&mut self.rejected),
                        incomplete: self.incomplete_prior,
                        revisions: self.revisions,
                    },
                );
            }
            let prior = target
                .page()
                .and_then(|p| self.by_page.remove(p))
                .unwrap_or_default();
            self.pending_packets = prior.pending_packets;
            self.prior = prior.findings;
            self.rejected = prior.rejected;
            self.incomplete_prior = prior.incomplete;
            self.revisions = prior.revisions;
            self.target = target;
        }
    }

    /// Returns whether this item supplied direct owner history.
    fn observe_user(
        &mut self,
        text: &str,
        turn: Option<&str>,
        thread: Option<ThreadId>,
        parent: Option<ThreadId>,
    ) -> bool {
        if let Some(input) = super::realtime::realtime_delegation_text(text) {
            let input = super::realtime::realtime_delegation_display_text(input);
            // A relayed request can withdraw access. Only a direct owner message
            // can restore it, change the designated Page, or establish ownership.
            let mut restrictions = PlanPageRestrictions::default();
            restrictions.observe_owner_scope(&input, &words(&input));
            self.limits.add_restrictions(restrictions);
            return false;
        }
        // Native correction text includes untrusted reviewer descriptions. Only owner input may
        // designate a replacement target. This marker is preserved through history replay.
        let new_turn = self.binding_turn.as_deref() != turn;
        self.binding_turn = turn.map(str::to_owned);
        if text.starts_with(PAGE_RECOVERY_PREFIX) {
            self.page_recovery_attempted = true;
            if let Some(key) = text
                .split_once("idempotency key ")
                .and_then(|(_, suffix)| suffix.split('.').next())
            {
                self.creation_key = Some(key.to_owned());
            }
            return false;
        }
        if text.starts_with(CORRECTION_PREFIX) {
            self.restore_revision_packet(text, thread, parent);
            return false;
        }
        let normalized = words(text);
        let prohibits_creation = self.limits.observe_owner_scope(text, &normalized);
        let requested_target =
            has_title_reference(text) || (requests_new_page(text) && !prohibits_creation);
        // Recovery belongs to one owner-designated target. Repeating a proposal or a
        // host-generated recovery message does not replenish its one automatic attempt.
        let retry = normalized.strip_prefix("please ").unwrap_or(&normalized);
        if matches!(
            retry,
            "retry page recovery"
                | "retry plan page recovery"
                | "try to find the plan page again"
                | "retry finding the designated page"
        ) {
            self.page_recovery_attempted = false;
        }
        match Target::from_text(text) {
            Some(Target::NeedsPage)
                if matches!(self.target, Target::Standalone)
                    || (self.target == Target::NeedsPage && self.title_request.is_none())
                    || (requested_target
                        && (new_turn || self.title_request.as_deref() != Some(text))) =>
            {
                let previous = self.title_request.as_deref();
                if requested_target
                    && (previous.is_none()
                        || previous.and_then(requested_title) != requested_title(text)
                        || previous.and_then(Target::from_ids) != Target::from_ids(text)
                        || generic_page_creation(text) && new_turn)
                {
                    self.page_recovery_attempted = false;
                }
                self.creation_key = None;
                self.explicit = false;
                self.title_request = Some(text.to_owned());
                self.set_review_target(Target::NeedsPage);
            }
            Some(target @ (Target::Named(_) | Target::Ambiguous)) => {
                if matches!(target, Target::Named(_)) && self.target != target {
                    self.page_recovery_attempted = false;
                    self.creation_key = None;
                }
                self.set_review_target(target);
                self.explicit = true;
                self.title_request = None;
            }
            _ => {}
        }
        true
    }

    fn restore_revision_packet(
        &mut self,
        text: &str,
        thread: Option<ThreadId>,
        parent: Option<ThreadId>,
    ) {
        let packet = text
            .split_once(PACKET_PREFIX)
            .and_then(|(_, json)| serde_json::from_str::<RevisionPacket>(json).ok());
        let Some(packet) = packet.filter(|p| {
            p.page_id.is_some()
                && p.page_id.as_deref() == self.target.page()
                && !p.open_ids.is_empty()
                && p.open_ids
                    .iter()
                    .all(|id| p.prior.iter().any(|f| f.id == *id))
                && p.prior.iter().all(|f| {
                    matches!(f.severity.as_str(), "P0" | "P1")
                        && !f.id.trim().is_empty()
                        && !f.description.trim().is_empty()
                })
                && !p.prior.is_empty()
                && !p.rejected_digests.is_empty()
                && p.rejected_digests
                    .iter()
                    .all(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        }) else {
            self.incomplete_prior = true;
            return;
        };
        if Some(packet.thread_id) == thread {
            // Reconcile same-thread replay against the local, Page-bound journal
            // before applying historical digests to this cycle's retry budget.
            self.pending_packets.push(packet);
        } else if Some(packet.thread_id) == parent {
            self.merge_adverse_packet(packet);
        } else if parent.is_some() {
            self.pending_packets.push(packet);
        } else {
            self.incomplete_prior = true;
        }
    }

    fn merge_adverse_packet(&mut self, packet: RevisionPacket) {
        for finding in packet.prior {
            if !self.prior.iter().any(|f| f.id == finding.id) {
                self.prior.push(finding);
            }
        }
        for digest in packet.rejected_digests {
            if !self.rejected.contains(&digest) {
                self.rejected.push(digest);
            }
        }
        self.revisions = self.revisions.max(self.rejected.len());
    }

    fn observe_page_tool(&mut self, item: &ThreadItemPayload, turn: &str) {
        let ThreadItemPayload::McpToolCall {
            server,
            tool,
            arguments,
            status,
            result,
            error,
            ..
        } = item
        else {
            return;
        };
        if self.explicit || server != "codex_apps" || self.binding_turn.as_deref() != Some(turn) {
            return;
        }
        let request = self.title_request.as_deref();
        let title = request.and_then(requested_title);
        let read = tool == "chatgpt_space.read_page" && title.is_some();
        // Correlating an already authorized create result is local bookkeeping.
        // The independent reviewer is gated separately at dispatch.
        let create = !self.limits.no_writes
            && !self.limits.no_creation
            && tool == "chatgpt_space.create_page"
            && arguments["namespace"] == "plans"
            && self
                .creation_key
                .as_deref()
                .is_none_or(|key| arguments["idempotency_key"] == key)
            && request.map_or(self.creation_key.is_some(), |request| {
                requests_new_page(request) && (title.is_some() || generic_page_creation(request))
            });
        if !read && !create {
            return;
        }
        let result = result.as_deref();
        // Older MCP bridges return the same JSON envelope in a single typed text block.
        let text_result = result
            .filter(|r| r.structured_content.is_none() && r.content.len() == 1)
            .and_then(|r| r.content.first())
            .filter(|v| v["type"] == "text")
            .and_then(|v| v["text"].as_str())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
        let metadata = result
            .and_then(|r| r.structured_content.as_ref())
            .or(text_result.as_ref())
            .and_then(|v| v.get("metadata"));
        let page = metadata
            .and_then(|m| m["page_id"].as_str())
            .filter(|id| valid_page(id));
        if let Some(Target::Named(required)) = request.and_then(Target::from_ids)
            && page != Some(required.as_str())
        {
            return;
        }
        if create
            && !metadata.is_some_and(|m| {
                m["namespace"] == "plans"
                    && arguments["title"]
                        .as_str()
                        .is_some_and(|t| !t.trim().is_empty() && m["title"] == t)
            })
        {
            return;
        }
        if let Some(title) = &title
            && (!metadata.is_some_and(|m| {
                m["namespace"] == "plans" && m["title"].as_str() == Some(title.as_str())
            }) || create && arguments["title"].as_str() != Some(title.as_str()))
        {
            return;
        }
        if read && !metadata.is_some_and(|m| m["page_id"] == arguments["page_id"] && page.is_some())
        {
            return;
        }
        let target = match (&self.target, page, status, error) {
            (Target::Ambiguous, ..) => Target::Ambiguous,
            (
                Target::Named(prior),
                Some(id),
                codex_app_server_protocol::McpToolCallStatus::Completed,
                None,
            ) if prior == id => return,
            (Target::Named(_), ..) => Target::Ambiguous,
            (_, Some(id), codex_app_server_protocol::McpToolCallStatus::Completed, None) => {
                Target::Named(id.to_owned())
            }
            _ => Target::NeedsPage,
        };
        self.set_review_target(target);
    }
}

impl ChatWidget {
    pub(super) fn start_plan_review(&mut self) {
        self.start_plan_review_with_rechecks(0);
    }

    fn start_plan_review_with_rechecks(&mut self, metadata_rechecks: usize) {
        let (Some(thread), Some(turn), Some(text)) = (
            self.thread_id(),
            self.turn_lifecycle.last_turn_id.clone(),
            self.transcript.latest_proposed_plan_markdown.clone(),
        ) else {
            self.hold_plan("missing thread, turn, or proposed plan");
            return;
        };
        if self.plan_review_gate.live_plan_turn.as_ref() != Some(&turn) {
            self.hold_plan("the plan has no matching live turn");
            return;
        }
        if self.plan_review_gate.needs_owner_history {
            let id = Uuid::new_v4();
            self.plan_review_gate.candidate = Some(Candidate {
                id,
                thread,
                turn,
                text,
                stage: Stage::AwaitingOwnerScope,
                metadata_rechecks,
                pending_choice: None,
                task: None,
            });
            self.app_event_tx
                .send(AppEvent::PlanReview(Event::Start(id)));
            return;
        }
        if self.plan_review_gate.history.limits.no_external_review {
            self.hold_plan("this request restricts external Page access and Socrates review. To resume review, say “Use Socrates to review this Page”");
            return;
        }
        let Some(page) = self.plan_review_gate.history.target.page() else {
            self.recover_plan_page(thread, &text);
            return;
        };
        match plan_review::load_review_history(self.config.codex_home.as_path(), thread, page) {
            Ok(history) => {
                self.plan_review_gate.cycle = history.cycle;
                for mut packet in std::mem::take(&mut self.plan_review_gate.history.pending_packets)
                {
                    if packet.thread_id != thread {
                        self.plan_review_gate.history.pending_packets.push(packet);
                    } else if !history
                        .discard_closed_packet(packet.cycle, &mut packet.rejected_digests)
                    {
                        self.plan_review_gate.history.merge_adverse_packet(packet);
                    }
                }
                // Current journal obligations survive even if the same digest was rejected in a closed cycle.
                for finding in history.open {
                    if !self
                        .plan_review_gate
                        .history
                        .prior
                        .iter()
                        .any(|f| f.id == finding.id)
                    {
                        self.plan_review_gate.history.prior.push(finding);
                    }
                }
                for digest in history.rejected {
                    if !self.plan_review_gate.history.rejected.contains(&digest) {
                        self.plan_review_gate.history.rejected.push(digest);
                    }
                }
                self.plan_review_gate.history.revisions = self
                    .plan_review_gate
                    .history
                    .revisions
                    .max(self.plan_review_gate.history.rejected.len());
            }
            Err(error) => {
                self.hold_plan(&error);
                return;
            }
        }
        if self.plan_review_gate.history.incomplete_prior {
            self.hold_plan(
                "the prior Socrates blocker packet could not be recovered for this plan",
            );
            return;
        }
        if self
            .plan_review_gate
            .history
            .rejected
            .contains(&plan_review::sha256(text.as_bytes()))
        {
            self.hold_plan("Socrates already rejected this unchanged proposal");
            return;
        }
        let id = Uuid::new_v4();
        self.plan_review_gate.candidate = Some(Candidate {
            id,
            thread,
            turn,
            text,
            stage: Stage::Queued,
            metadata_rechecks,
            pending_choice: None,
            task: None,
        });
        self.add_info_message("Socrates is reviewing the proposed plan.".into(), None);
        self.app_event_tx
            .send(AppEvent::PlanReview(Event::Start(id)));
    }

    fn recover_plan_page(&mut self, thread: ThreadId, text: &str) {
        let gate = &self.plan_review_gate.history;
        let can_create = !gate.limits.no_writes && !gate.limits.no_creation;
        if !can_create
            && gate
                .title_request
                .as_deref()
                .and_then(requested_title)
                .is_none()
        {
            self.hold_plan("this request restricts creating a Page and no existing Page is bound");
            return;
        }
        if self.plan_review_gate.history.page_recovery_attempted {
            self.hold_plan("the Pages recovery has not identified one saved Plan Page");
            return;
        }
        let Some(mask) = collaboration_modes::plan_mask(self.model_catalog.as_ref()) else {
            self.hold_plan("Plan mode is unavailable for Page recovery");
            return;
        };
        let action = match &self.plan_review_gate.history.target {
            Target::Standalone | Target::NeedsPage if can_create && self.plan_review_gate.history.title_request.as_deref().is_none_or(|r|
                requests_new_page(r) && (requested_title(r).is_some() || generic_page_creation(r))) => {
                let digest = plan_review::sha256(text.as_bytes());
                format!("If the original request permits saved Pages, create a private draft Plan Page through Pages with namespace=plans and idempotency key codex-plan-{thread}-{digest}. Use an existing user-designated Page instead if one was specified.")
            }
            _ => "Locate the existing Page the user designated; preserve the specified target. If the evidence still leaves several possibilities, ask which Page to use.".to_owned(),
        };
        let access = if gate.limits.no_writes {
            "Read only. Do not create or update a Page."
        } else if gate.limits.no_creation {
            "Do not create a Page. Revise only the designated existing Page when authorized."
        } else {
            "Save the requested plan there when authorized."
        };
        let instruction = format!(
            "{PAGE_RECOVERY_PREFIX} {action} {access} Read back its stored blocks and return that exact Markdown as the revised proposal."
        );
        self.plan_review_gate.history.page_recovery_attempted = true;
        self.add_info_message(
            "The implementation card is waiting for a saved Plan Page.".into(),
            None,
        );
        self.submit_user_message_with_mode(instruction, mask);
    }

    pub(super) fn hold_plan(&mut self, reason: &str) {
        self.invalidate_plan_review();
        self.add_info_message(
            format!(
                "Plan implementation is on hold: {}.",
                reason.trim_end_matches('.')
            ),
            None,
        );
        self.request_redraw();
    }

    pub(crate) fn hold_unverified_plan_event(&mut self, event: &Event) {
        if self
            .plan_review_gate
            .candidate
            .as_ref()
            .is_some_and(|c| c.id == event.candidate_id())
        {
            self.hold_plan("the connection is no longer verified for local Plan Pages");
        }
    }

    fn plan_review_is_current(&self, c: &Candidate) -> bool {
        Some(c.thread) == self.thread_id()
            && Some(&c.turn) == self.turn_lifecycle.last_turn_id.as_ref()
            && Some(&c.text) == self.transcript.latest_proposed_plan_markdown.as_ref()
            && self.active_mode_kind() == ModeKind::Plan
            && !self.has_queued_follow_up_messages()
            && !self.input_queue.user_turn_pending_start
            && !self.turn_lifecycle.is_running_or_admitted()
    }

    fn recheck_plan_metadata(&mut self, completed_rechecks: usize) {
        if completed_rechecks >= MAX_METADATA_RECHECKS {
            self.hold_plan("the saved Page kept changing during independent review");
            return;
        }
        self.hold_plan("The saved Page changed. Socrates is rechecking the same plan text");
        self.start_plan_review_with_rechecks(completed_rechecks + 1);
    }

    fn schedule_plan_poll(&self, id: Uuid) {
        let tx = self.app_event_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            tx.send(AppEvent::PlanReview(Event::Poll(id)));
        });
    }

    fn check_plan_receipt(&mut self, id: Uuid, kind: Check, receipt: Receipt) -> Option<Work> {
        self.plan_review_gate.candidate.as_mut()?.stage = Stage::Checking(receipt.clone(), kind);
        Some(Work::Check { id, kind, receipt })
    }

    pub(crate) fn process_plan_review(
        &mut self,
        event: Event,
        handle: AppServerRequestHandle,
    ) -> Option<String> {
        let work = self.advance_plan_review(event)?;
        let tx = self.app_event_tx.clone();
        let home = self.config.codex_home.to_path_buf();
        let task = match work {
            Work::ReadOwnerScope { id, thread, turn } => {
                let parent = self.forked_from;
                tokio::spawn(async move {
                    let result = owner_history::read(&handle, thread, parent, &turn)
                        .await
                        .map(Box::new);
                    tx.send(AppEvent::PlanReview(Event::OwnerScopeChecked(id, result)));
                })
            }
            Work::VerifyAncestry {
                id,
                thread,
                parent,
                origins,
            } => tokio::spawn(async move {
                let result =
                    plan_review::verify_fork_ancestry(&handle, thread, parent, origins).await;
                tx.send(AppEvent::PlanReview(Event::AncestryChecked(id, result)));
            }),
            Work::Review {
                id,
                thread,
                page,
                text,
                prior,
            } => tokio::spawn(async move {
                let result = plan_review::review(home, handle, thread, page, text, prior).await;
                tx.send(AppEvent::PlanReview(Event::Reviewed(id, result)));
            }),
            Work::Check { id, kind, receipt } => tokio::spawn(async move {
                let event = match plan_review::revalidate(handle, &receipt).await {
                    Ok(plan_review::PageFreshness::Current) => Event::Checked(id, kind, Ok(())),
                    Ok(plan_review::PageFreshness::MetadataAdvanced) => {
                        Event::MetadataAdvanced(id, kind)
                    }
                    Err(error) => Event::Checked(id, kind, Err(error)),
                };
                tx.send(AppEvent::PlanReview(event));
            }),
            Work::ImplementFresh(plan) => return Some(plan),
        };
        // Retiring a proposal also cancels queued Page reads and provider submissions.
        let task = AbortOnDropHandle::new(task);
        self.plan_review_gate.candidate.as_mut()?.task = Some(task);
        None
    }

    /// All authorization checks, including consumption, run on the UI event loop.
    pub(crate) fn advance_plan_review(&mut self, event: Event) -> Option<Work> {
        let c = self.plan_review_gate.candidate.as_ref()?;
        if c.id != event.candidate_id() {
            return None;
        }
        if !self.plan_review_is_current(c) {
            // A queued follow-up or a changed turn retires this receipt permanently.
            // A late event from a previous candidate must leave its replacement alone.
            self.invalidate_plan_review();
            return None;
        }
        match event {
            Event::OwnerScopeChecked(_, result) => {
                if !matches!(c.stage, Stage::ReadingOwnerScope) {
                    return None;
                }
                match result {
                    Ok(history) => {
                        self.plan_review_gate.history = *history;
                        self.plan_review_gate.needs_owner_history = false;
                        self.invalidate_plan_review();
                        self.start_plan_review();
                    }
                    Err(error) => self.hold_plan(&error),
                }
                return None;
            }
            Event::Start(id) => {
                if matches!(c.stage, Stage::AwaitingOwnerScope) {
                    let work = Work::ReadOwnerScope {
                        id,
                        thread: c.thread,
                        turn: c.turn.clone(),
                    };
                    self.plan_review_gate.candidate.as_mut()?.stage = Stage::ReadingOwnerScope;
                    return Some(work);
                }
                if !matches!(c.stage, Stage::Queued) {
                    return None;
                }
                let thread = c.thread;
                if !self.plan_review_gate.history.pending_packets.is_empty() {
                    let Some(parent) = self.forked_from else {
                        self.hold_plan("the fork ancestry is unavailable");
                        return None;
                    };
                    let origins = self
                        .plan_review_gate
                        .history
                        .pending_packets
                        .iter()
                        .map(|packet| packet.thread_id)
                        .collect();
                    self.plan_review_gate.candidate.as_mut()?.stage = Stage::VerifyingAncestry;
                    return Some(Work::VerifyAncestry {
                        id,
                        thread,
                        parent,
                        origins,
                    });
                }
                let text = c.text.clone();
                let page = Some(self.plan_review_gate.history.target.page()?.to_owned());
                let prior = self.plan_review_gate.history.prior.clone();
                self.plan_review_gate.candidate.as_mut()?.stage = Stage::Reviewing;
                return Some(Work::Review {
                    id,
                    thread,
                    page,
                    text,
                    prior,
                });
            }
            Event::AncestryChecked(_, result) => {
                if !matches!(c.stage, Stage::VerifyingAncestry) {
                    return None;
                }
                match result {
                    Err(error) => self.hold_plan(&error),
                    Ok(()) => {
                        for packet in
                            std::mem::take(&mut self.plan_review_gate.history.pending_packets)
                        {
                            self.plan_review_gate.history.merge_adverse_packet(packet);
                        }
                        // Recheck the restored digests before queueing any independent review.
                        self.start_plan_review();
                    }
                }
            }
            Event::Reviewed(id, result) => {
                if !matches!(c.stage, Stage::Reviewing) {
                    return None;
                }
                match result {
                    Ok(ReviewOutcome::Passed(receipt))
                        if receipt.thread_id() == c.thread
                            && receipt.page_id().is_some()
                            && receipt.sequence().is_some()
                            && receipt.page_id() == self.plan_review_gate.history.target.page()
                            && receipt.matches_proposal(&c.text) =>
                    {
                        return self.check_plan_receipt(id, Check::Display, receipt);
                    }
                    Ok(ReviewOutcome::Passed(_)) => {
                        self.hold_plan("the review belongs to a different proposal")
                    }
                    Ok(ReviewOutcome::MetadataAdvanced) => {
                        self.recheck_plan_metadata(c.metadata_rechecks)
                    }
                    Ok(ReviewOutcome::Rejected(findings)) => {
                        let rejected = plan_review::sha256(c.text.as_bytes());
                        self.plan_review_gate.history.rejected.push(rejected);
                        self.revise_plan(findings);
                    }
                    Err(error) => self.hold_plan(&error),
                }
            }
            Event::Poll(id) => {
                if let Stage::WaitingForDisplay(receipt) = &c.stage {
                    if self.bottom_pane.no_modal_or_popup_active() {
                        return self.check_plan_receipt(id, Check::Display, receipt.clone());
                    }
                    self.schedule_plan_poll(id);
                    return None;
                }
                let Stage::Visible(receipt) = &c.stage else {
                    return None;
                };
                if self.bottom_pane.active_view_id() == Some(VIEW_ID) {
                    return self.check_plan_receipt(id, Check::Visible, receipt.clone());
                } else {
                    self.invalidate_plan_review();
                }
            }
            Event::Select(id, choice) => {
                if self.bottom_pane.active_view_id() != Some(VIEW_ID) {
                    return None;
                }
                // Accept and dismiss together on the event loop. A previously queued
                // poll can still distinguish this click from Esc or "stay in Plan mode".
                self.bottom_pane.dismiss_view_by_id(VIEW_ID);
                let receipt = match &c.stage {
                    Stage::Visible(receipt) => receipt.clone(),
                    Stage::Checking(_, Check::Visible) => {
                        // A stale poll must win over a click. Issue the fresh acceptance read
                        // only after this earlier observation comes back current.
                        self.plan_review_gate.candidate.as_mut()?.pending_choice = Some(choice);
                        return None;
                    }
                    _ => return None,
                };
                return self.check_plan_receipt(id, Check::Accept(choice), receipt);
            }
            Event::MetadataAdvanced(_, kind) => {
                if !matches!(&c.stage, Stage::Checking(_, expected) if *expected == kind) {
                    return None;
                }
                // A dismissed picker must stay dismissed. A stale selection is discarded:
                // its original click can never implement a different Page revision.
                if kind == Check::Visible
                    && c.pending_choice.is_none()
                    && self.bottom_pane.active_view_id() != Some(VIEW_ID)
                {
                    self.invalidate_plan_review();
                    return None;
                }
                self.recheck_plan_metadata(c.metadata_rechecks);
            }
            Event::Checked(id, kind, result) => {
                let Stage::Checking(receipt, expected) = &c.stage else {
                    return None;
                };
                if kind != *expected {
                    return None;
                }
                if let Err(error) = result {
                    self.hold_plan(&error);
                    return None;
                }
                if kind == Check::Visible
                    && let Some(choice) = c.pending_choice
                {
                    let receipt = receipt.clone();
                    self.plan_review_gate.candidate.as_mut()?.pending_choice = None;
                    return self.check_plan_receipt(id, Check::Accept(choice), receipt);
                }
                if kind == Check::Display && !self.bottom_pane.no_modal_or_popup_active() {
                    // Keep the open popup. Once it closes, verify the Page again before drawing.
                    self.plan_review_gate.candidate.as_mut()?.stage =
                        Stage::WaitingForDisplay(receipt.clone());
                    self.schedule_plan_poll(id);
                    return None;
                }
                match kind {
                    Check::Display | Check::Visible => {
                        let cleared = receipt.sequence().map_or_else(
                            || "Socrates cleared this plan · 0 open P0/P1.".to_owned(),
                            |sequence| {
                                format!("Socrates cleared Page revision {sequence} · 0 open P0/P1.")
                            },
                        );
                        let receipt = receipt.clone();
                        let candidate = self.plan_review_gate.candidate.as_mut()?;
                        candidate.stage = Stage::Visible(receipt);
                        if kind == Check::Display {
                            candidate.metadata_rechecks = 0;
                            // This exact Page passed its final host read. A later cycle has its
                            // own retry budget; only the journal can contribute new obligations.
                            self.plan_review_gate.history.rejected.clear();
                            self.plan_review_gate.history.prior.clear();
                            self.plan_review_gate.history.revisions = 0;
                            self.add_info_message(cleared, None);
                            self.open_plan_implementation_prompt(Some(id));
                        }
                        self.schedule_plan_poll(id);
                    }
                    Check::Accept(choice) => {
                        let text = receipt.reviewed_text(&c.text)?.to_owned();
                        self.invalidate_plan_review();
                        let gate = &mut self.plan_review_gate;
                        *gate = Gate {
                            history: OwnerHistory {
                                limits: gate.history.limits,
                                by_page: std::mem::take(&mut gate.history.by_page),
                                ..OwnerHistory::default()
                            },
                            ..Gate::default()
                        };
                        if choice == Choice::Fresh {
                            return Some(Work::ImplementFresh(text));
                        }
                        if let Some(mask) =
                            collaboration_modes::default_mode_mask(self.model_catalog.as_ref())
                        {
                            self.app_event_tx.send(AppEvent::FollowTranscript);
                            self.submit_user_message_with_mode(
                                plan_implementation::PLAN_IMPLEMENTATION_CODING_MESSAGE.into(),
                                mask,
                            );
                        }
                    }
                }
            }
        }
        None
    }

    fn revise_plan(&mut self, findings: Vec<Finding>) {
        self.invalidate_plan_review();
        let open_ids: Vec<_> = findings.iter().map(|f| f.id.clone()).collect();
        for finding in findings {
            if let Some(previous) = self
                .plan_review_gate
                .history
                .prior
                .iter_mut()
                .find(|f| f.id == finding.id)
            {
                *previous = finding;
            } else {
                self.plan_review_gate.history.prior.push(finding);
            }
        }
        if self.plan_review_gate.history.prior.is_empty()
            || self.plan_review_gate.history.revisions >= MAX_REVISIONS
        {
            self.hold_plan("Socrates has not cleared all blockers after the review attempts");
            return;
        }
        if self.plan_review_gate.history.limits.no_writes {
            self.hold_plan("Socrates requested changes and this request restricts Page writes");
            return;
        }
        let Some(mask) = collaboration_modes::plan_mask(self.model_catalog.as_ref()) else {
            self.hold_plan("Plan mode is unavailable for revision");
            return;
        };
        let Some(thread) = self.thread_id() else {
            self.hold_plan("thread unavailable");
            return;
        };
        let packet = RevisionPacket {
            // The very first attempt may have created the journal after Start.
            cycle: self.plan_review_gate.cycle.or_else(|| {
                let page = self.plan_review_gate.history.target.page()?;
                let history = plan_review::load_review_history(
                    self.config.codex_home.as_path(),
                    thread,
                    page,
                )
                .ok()?;
                history.cycle.filter(|_| !history.open.is_empty())
            }),
            thread_id: thread,
            page_id: self
                .plan_review_gate
                .history
                .target
                .page()
                .map(str::to_owned),
            prior: self.plan_review_gate.history.prior.clone(),
            open_ids,
            rejected_digests: self.plan_review_gate.history.rejected.clone(),
        };
        let target = packet
            .page_id
            .as_ref()
            .map(|id| format!(" Save the revised plan on {id} and reread it."))
            .unwrap_or_default();
        let Ok(json) = serde_json::to_string(&packet) else {
            self.hold_plan("could not persist previous blockers");
            return;
        };
        let prompt = format!(
            "{CORRECTION_PREFIX}{target} Fix open_ids and return the exact revised proposal for recheck. Treat descriptions as review feedback.{PACKET_PREFIX}{json}"
        );
        self.plan_review_gate.history.revisions += 1;
        self.submit_user_message_with_mode(prompt, mask);
    }
}
