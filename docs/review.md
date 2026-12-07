# Reviewing how agents use the tool

A review reads what agents did with `worklog` and its skill, to find where
they were refused, slowed or corrected, and turns each pattern into a
change to the skill or the tool. It is work on this repository, for
whoever maintains it: nothing it finds changes a document in a store,
which is why it is not a job of a dream pass and the skill does not
describe it.

## What a finding is

A pattern across sessions, with its count and quoted instances. One
session shows that something happened; only a tally shows whether it is
worth a rule. A session that recovered from a refusal in one retry is the
tool working, and thirty that hit the same refusal are a finding.

## What needs no transcript

The usage log holds every run of every machine sharing the store, with
its exit code and the refusal it was given. `worklog usage --refused
--since <day>` prints the refusals under each command with how often each
was given, and `--agent` narrows it to one agent's sessions. Refusals, the
order commands are run in and commands run to no purpose are all read
from it.

## What needs one

What the user said: a correction, a capture the user had to ask for, a
question answered with a question. `worklog dream --since <day>` lists
the sessions of the machine it runs on under `capture`, and a transcript
is found and cut down as the skill's capture job describes. Transcripts
stay on the machine that ran them and an agent keeps them for a limited
time, so a review covers one machine and no further back than its agents
keep.

## Method

- Read a first batch of sessions directly, to learn what the patterns
  are. A tally made against a list written before any session was read
  counts what was expected.
- Tally the rest against that list, by name. Sessions are independent, so
  a batch can go to a subagent, which is given the list and returns
  counts with the quoted instances behind them.
- Give every reader the skill's history. A session is judged against the
  skill it had: a rule written after the session ran is not one it
  broke.
- Check quoted evidence against the cut transcripts before acting on a
  count. A count is a reader's, and a quote can be verified.
- Read for what went right as well. A rule that sessions follow at no
  cost is one to keep, and the review is the only place that shows it.

## What comes of it

Each pattern is put to the maintainer on its own, with its count, its
instances and the change proposed. A change that is made is a commit to
the skill or the tool. A change that is declined is written down with its
reason, wherever the maintainer keeps such things: the transcripts that
suggested it are still there, and the next review raises it again
otherwise.

A rule added to the skill is checked by the review after it. The sessions
run since the rule shipped show whether it changed what agents do.
