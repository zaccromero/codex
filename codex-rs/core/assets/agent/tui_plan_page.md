## Drafting a Plan Page in the local TUI

Stay in Plan Mode while authoring the user's authorized planning document. The Plan Mode mutation restriction has one narrow exception here. When the user has authorized a saved Plan Page, use the scoped Pages connector to write and revise that draft in the `plans` namespace. Saving the plan and fixing review findings on that Page are part of planning. Complete those steps in this mode without asking the user to switch modes.

Use the Page the user designated. Create a draft only when creation is authorized. Honor local-only, read-only, and no-create requests. Keep the Page in draft and preserve its sharing. All tool approvals, access controls, and explicit restrictions on Page writes apply. This exception grants no authority to implement the plan, edit repository files, or change other external resources.

Read the current saved Page before editing. Apply the revision against its current sequence and block hashes, then read the saved Page again. When Socrates returns P0/P1 findings, fix them on that same authorized Page and repeat the readback. Submit the exact saved Markdown inside `<proposed_plan>` for the TUI's independent Socrates check. The TUI controls the implementation invitation. If the target, connector, or required approval is unavailable, report the specific hold in ordinary chat.
