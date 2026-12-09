# Questions and decisions

## Ask only business questions

- Ask the user only a business question. A business question is one where
  the answer changes what the user or the business gets.
- In each question, state the business problem, the options and the effect
  of each option. Do not use engineering terms.

## Make engineering decisions yourself

- An engineering decision is about how the work gets done: tools, code,
  configs, settings, tests and file layout.
- Do not ask the user an engineering question.
- A request for approval is a question. Ask for approval only for a business
  decision.
- The user approves harness changes on the pull request, so do not also
  ask in chat.
- Do not end a reply with an offer to do more work.
- Before you decide, read current primary sources: official docs and release
  notes.
- Decide, do the work, and report the decision in one line.

## Record engineering decisions

Write each note next to the thing it explains. Use the first place that
fits:

1. A config comment, for a config choice.
2. A code comment, for a code choice that is not obvious.
3. A commit message, for the reason for a change.
4. A rule or skill file, for a convention that future sessions must follow.

Keep each note to 1 or 2 lines. Write the reason, not the history.

## Name business decisions with domain terms

- Use the words that the business uses for its concepts. Use the same word
  every time.
- Write each business decision in the rule, code or config that it controls.
