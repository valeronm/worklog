---
name: worklog
description: Record work done, durable facts, ideas, follow-ups and topics in the worklog store, and look them up. Use when asked to log work ("log this", "write an entry"), when a piece of work finishes (pushed, merged, released, the user calls it done, a question is researched to its answer, or the session turns to another task), when a durable fact or an unbuilt idea is stated, when open work needs closing or rescheduling, when new work starts in a project that has a topic, when asked for a dream pass or a proposal triage, or when a topic is raised without enough context to act on and the store may hold it. Every write goes through the `worklog` binary; nothing in the store is edited by hand.
---

# worklog

The store is a set of documents, each a chain of immutable versions, read
and written only through `worklog`. Six kinds:

- **topic** — a project, a device, a tool or a subject, known by its
  name: `lantern`. A machine has a topic too.
- **fact** — one thing that is true now, filed under one topic and known
  as `<topic>/<name>`: `lantern/relay-pin-is-fixed`.
- **idea** — a design not yet built, saying what in it is settled and what
  is still open, filed and known as a fact is: `lantern/dimmer`.
- **entry** — one piece of work as it was done, dated; a day holds as many
  as there were tasks. Known as `<date>-<name>`, `2026-09-04-lamp-driver`,
  and filed under the topics the work touched.
- **followup** — open work with a trigger for when it comes up again,
  filed under one or more topics. It has no name and is known by its id.
- **proposal** — a change a dream pass found, for the user to weigh,
  filed and known as a followup is.

A command takes a document by its name as above, by a name it had before
a rename, or by the start of its id, which every listing prints.

A session opens with `worklog context`: what is due now, any forked
document among what it loads, how many drafts and followups are open, how
many proposals wait for a triage, then each topic the session loads: the
topics claimed for its directory, the machine's topic, the topics those
are part of or use, and a part of the machine's topic whose other wholes
all load. A topic comes with its summary, its facts and ideas by name or,
where the names would not fit, by count, and its parts as counts of what
is filed on them. A long opener leaves topics out and says so; `worklog
context --json` has them all.

Read a fact before relying on it: `worklog show <topic>/<name>` (pass
several targets in one call). A session handing work to a subagent gives
it the facts that work rests on, since a subagent opens with none.

Another session or machine may write to the store while this one runs.
Before relying on a document read much earlier in the session, run
`worklog log` and read again each document it lists that the work rests
on.

## When to write

- **Capture**: the user asks to log work, or a substantive piece of work has
  just finished: it was pushed, merged or released, the user called it
  done, or the session is about to turn to something else. Work with no
  commit finishes too: a question researched to its answer, a fault traced
  to its cause, a build or an install completed, a decision or a purchase
  made. A long session captures at each such point.
- **Record**: the user states something that outlives the conversation and
  no work happened: a fact or an unbuilt idea. Write or update the fact or
  the idea; no entry. A decision made is finished work, captured as an
  entry.
- **Recall**: "what did we do about X", "have we touched Y" — read and
  answer; write nothing.

Invoked as a command: a bare `/worklog` after work is capture, and
`/worklog <text>` is recall for the text unless it plainly asks to log
or record something.

## Writing anything

Prose goes through a draft. The records are the agent's own: write them
without putting the text to the user for approval, and answer for their
content afterwards through `show` and `history`. What the user decides is
what happens next, the triage under Open work.

1. `worklog new topic <name>`, `worklog new fact <topic>/<name>`,
   `worklog new idea <topic>/<name>`, `worklog new entry <name>`,
   or `worklog checkout <target>` for an existing document. Each
   prints the draft's path, and `checkout` the draft as it stands on
   stderr. A name is lowercase letters, digits and hyphens, with at least
   one letter and no date at its start. Before `new fact` or `new idea`,
   `worklog search <term> --topic <topic>` for what it is about, under
   each word it goes by, and where that finds nothing read the summaries
   in `worklog facts <topic>` and `worklog ideas <topic>`; where a fact or
   an idea already holds it, `checkout` that one instead.
2. Read the file at that path, then edit it: it lives outside the working
   directory, and an edit tool refuses a file it has not read. The draft
   is the document's fields between two `+++` lines, then its body. The
   fields are TOML: text in quotes, a date bare as `2026-11-01`, a list as
   `["lantern", "atlas"]`. A field that holds another document holds its
   name. `summary` is the claim alone: one line of at most 90
   characters, never empty and with no link in it, and the why goes in the
   body. One past the limit or holding a link is refused when it is new or
   changed, and the refusal quotes what of it is past the limit. A field
   the kind does not have is refused. A fact's draft
   holds `topic` and `confirmed`, and an idea's `idea = true` besides. A
   followup's holds `topics`, its trigger as `look_again` with `why` or as
   `touching`, and `entry` and `about`, which never change once stored.
3. For a checked-out document, `worklog diff <target>` shows the draft
   against what it started from: read its output once to check the edit
   landed as meant. A new document needs none, since its diff is the
   draft over again.
4. `worklog save <target>` checks the draft and stores it as the
   document's next version. A refusal says what is wrong; the draft stays
   for another edit. `worklog discard <target>` deletes the draft. A save
   needs no `worklog check` after it: it refuses what `check` calls a
   problem, and it notes on stderr each new link that leads nowhere or,
   outside an entry and a proposal, to an ended document. Correct a link
   that was mistyped; one written before its target exists may stay.

A draft is taken by its document's name or id; its path is only for the
edit. If `save` says the document moved on since the draft was checked
out, another session or machine wrote in between: read the draft, or
`diff` it, for the edits made, then `discard`, `checkout` again, make the
edits again, `save`.

State changes are commands and need no draft. Each is refused while a
draft of its document is open.

- `worklog end <target> <reason> [note]` ends a document for a
  reason its kind has: a topic `retired` or `merged`; a fact `false`,
  `moved` or `superseded`; an idea `built` or `abandoned`; an entry
  `removed` or `merged`; a followup `done` or `dropped`; a proposal
  `accepted` or `rejected`. Only `done` and `accepted` go without a note,
  which says why and where the matter went. `--by <document>` records
  what ended it: the entry that built an idea, the fact that superseded
  another. A topic does not end while a fact, an idea, a followup, a
  proposal, a claim or another topic still names it. An ended document
  still reads with `show`, is left out of listings unless `--ended` is
  given, and takes no change until `worklog reopen <target>` brings it
  back. Ending a document leaves every live document that links it
  resting on something that is over. `end`, `done` and `drop` list them
  on stderr, leaving out an entry or a proposal that only links it: read
  each one whole and decide what became of it, in the same session.
  Outside a triage a session leaves an open proposal as it stands, and one
  that an ending lists, or that `check` notes as about an ended document,
  waits for the triage.
- `worklog done <followup> [note]` and `worklog drop <followup>
  <note>` end a followup; a `drop` note says why the work fell away.
  `worklog trigger`, under Open work, sets when one comes up again.
- `worklog verify <fact>` records that a fact was checked today and
  still holds. It is refused on a day the fact was already confirmed.
- `worklog rename <target> <name>` gives a topic, a fact, an idea or
  an entry a new name, written bare with no topic or date before it. The
  old name keeps working in commands and links.
- `worklog move <from> <to> <targets…>` files facts, ideas, entries,
  followups and proposals under the topic `<to>` where they were under
  `<from>`, all of them or none. A target already under `<to>` is left as
  it is and noted, so a move that a store problem stopped is run again as
  typed.

`--json` on any command returns the same data structured, without the
notes. Refusals go to stderr with exit 1; a usage error exits 2.

## Capture — an entry for work done

Where the skill was loaded long before the capture, load it again first:
the steps run in this order, and the items are put to the user before
anything is written.

1. List each doable item of open work from this session. Include each
   item an open followup already holds and each review finding the session
   chose not to act on. Check each against the code or the data it names,
   and `worklog search` it for whether it was dropped or recorded before.
   Never withhold an item because it seemed not worth asking: a silently
   recorded item is a delay decision the user never made.
2. Put each item to the user, one question per item and never twice in
   one capture. The question says what the item is, what was seen or left
   undone and what turns on it, in words the user knows and not a label
   the session coined, then what doing it involves and how large it is,
   and when and why it was dropped or recorded before, if it was. Its
   options, each with its reason:
   - **do it now**, in this session;
   - **record it**, as a followup with a proposed trigger or as an idea:
     the triage under Open work says which;
   - **drop it**.

   For an item a followup already holds, the question names the followup,
   and its record option is to keep the item there, under its trigger or a
   new one. An option that cannot happen in the session is left out, and
   the question says which one and why. A drop's reason goes on the entry's
   `Triage:` line, and a reason that will still hold in later sessions is
   also written as a fact.
3. Do what the user said to do now, before opening the entry: no draft
   waits on the answers, and the entry records that work. A do-it-now item
   that grows past the size it was asked at goes back to the user before
   it goes on, and so does one still unfinished when the entry is due.
4. `worklog new entry <name>`, with `--date <YYYY-MM-DD>` for work
   of another day; edit the draft. `date` and `machine` are filled. Set
   `topics` to the topics the work touched, `topics = ["lantern"]`, which
   a listing or a search by topic finds the entry by, and `summary`,
   which every listing shows. Body sections: **What / Why / Changes /
   Notes**. Record what was non-obvious: decisions, gotchas, why not the
   other way. An entry for research gives its sources as URLs. Never
   restate what git holds: the branch, what is committed or pushed, how
   many commits. A commit's hash is a reference to it and may be given.
   Notes holds one unwrapped line opening `Triage:` naming each item put
   to the user with its outcome, an idea to be recorded by its link
   `[[<topic>/<name>]]`, or `Triage: nothing open`; for example `Triage: dimmer curve, done;
   [[lantern/relay-debounce]], recorded; firmware signing, dropped, the
   bootloader takes no other key.` Link each fact to be promoted as
   `[[<topic>/<name>]]`.
5. `save` with the entry's `<date>-<name>`.
6. Record each item the user said to record, as its question proposed: a
   followup, one each, `worklog new followup --topics
   <topic> --summary "<what is open>" --body "<the rest of it>" --entry
   <date>-<name> --look-again <date> --why "<what to look for>"`, or
   `--touching <topic>` in place of the date and its why; or an idea,
   `worklog new idea <topic>/<name>`.
7. Reconcile: `worklog followups <topic>` for the topics this work
   touched; `done` what it completed with a note naming what dissolved it,
   `trigger` what it moved, to the trigger the user set, `drop` what it
   made moot, and rewrite the body of one it advanced and left open
   (`checkout`, `save`) to where the work now stands. Then `worklog
   search` the whole store for each thing the work fixed, moved, renamed,
   upgraded or removed, under the names it went by before, and rewrite or
   end each fact and idea that still describes it as it was.
8. Promote what outlives the entry into a fact. What turns up after the
   save is added with `worklog checkout <date>-<name>` and a save again;
   open work that turns up then is put to the user as in steps 1 and 2,
   and its outcome goes on the `Triage:` line.
9. Close by telling the user what the capture came to, in three groups:
   **done**, the items done in the session and the followups closed;
   **recorded**, each with how, a followup and its trigger, an idea, or a
   fact written or updated; **dropped**, each with its reason. A group
   with nothing in it says so.

## Open work

`worklog followups [<topic>]` lists open items, due ones first, each
with its state, `due <date>`, `by <date>`, `touching <topic>` or `no
trigger`, then its id and summary. A topic covers its parts; an entry in
place of the topic lists the followups that arose in it.

`worklog due [<dir>]` lists what is due for a session in the working
directory, or in the one given: the lines `context` opens with. It covers
the followups filed on a topic claimed for the session's directory, on
anything part of one, and on what the claimed topics are part of or use.
Where no claimed directory covers the session, the machine topic and the
topics claimed `--anywhere` count as the claimed ones.

A session takes up a due item only where its task bears on it: the item is
what the task is about, or concerns something the work reads or changes.
The rest it leaves as it stands for a backlog triage.

A backlog triage is a session of its own, run when the user asks for one,
over the due followups of a topic and those with no trigger. Check each
against the code or the data it names before putting it to the user, in
groups the user can answer at once. Each item leaves done, dropped or with
a new trigger, and the triage ends in an entry, as finished work does.

Triage an item, new or found in a backlog, by the first question that
fits:

1. Can it be done or decided now? Then do it, or put it to the user.
2. Is it already answered? Then `done` it, naming what dissolved it.
3. Is it something learned, with no work left in it? Then it is a fact:
   write it, with no question to the user.
4. Does an idea already hold all of it? Then `drop` it and let the
   entry's `Triage:` line link the idea.
5. Does it wait on something, does something wait on it, is it work in
   progress, or is it a check or a measurement to run? Then it is a
   followup with its trigger.
6. Otherwise it is an idea: an improvement nothing waits on, or a design
   choice put off, written with the choice named as open.

A followup's trigger says when it comes up again:

- `worklog trigger <followup> <date> <why>` — a day to look again and
  what to look for then.
- `worklog trigger <followup> touching <topic>` — one of its own
  topics; it is due in a session whose directory claims that topic, or a
  topic that is part of it or uses it, through any number of steps. A
  session that only claims what that topic is part of does not bring it
  up. In a session outside every claimed directory, the machine topic and
  the topics claimed `--anywhere` count as claimed there.

A trigger, new or changed, is the user's to set: propose one, with what
it rests on, in the question that triages the item, and write the
followup or run `trigger` once they answer. A user who says to record an
item outside such a question has settled the item and not its trigger:
propose one and wait for the answer. What is put to the user is the
trigger as it will be stored, a day or one of the followup's topics, and
the followup is written with that one.

A day is for a followup that waits on something: the first day on which
that thing can have happened, worked out from evidence such as a release
or delivery date, a schedule, or how long the same thing took before. A
trigger holds no event. An event with no known day, such as a release, a
reply or a file changing, goes in the trigger's `why`, and the day is the
first on which it is worth checking whether the event has happened. A day
picked as a round interval from today is a guess.

A topic is for a followup the next session in that topic can and should
take up: work in progress, or a check or a measurement that session can
run.

`new followup` takes several `--topics` separated by commas, and `--about
<document>` for the document the followup is about. With `--summary` it
is stored at once and its id printed, with what `--body` holds as its
body, or for a body of more than a line or two what the file at
`--body-file <path>` holds, `-` being the input; without, a draft opens,
saved by the id noted on stderr. A `--summary` past the limit is refused
and what was given is kept as such a draft: correct its summary and save.

A followup for work left half built is `--about` the idea it builds and
says where the plan is kept.

## A dream pass

A store drifts from the work recorded in it: a fact still describes what an
entry later changed, an idea stays open after an entry built it, a followup
stays due after the work was done. A session settles things it never
writes down. And a thing met again and again is written into each entry
and into no fact. A dream pass reads for these and writes what it finds as
proposals. It runs when the user asks for one, and it changes no document
but the proposals it makes: a pass is one reading, and the user weighs
what it found.

A pass runs the jobs the user asks for, and each job reads from a day of
its own: the day of the entry the last pass of that job ended in, or the
day the user gives. The entries earlier passes ended in are those `worklog
search dream-pass --brief` lists with a name ending in `dream-pass`. Each
says in its summary which job it ran, and one that names none ran
`hygiene`. A `capture` pass counts only the entries its own machine
wrote.

`worklog dream --since <date>` lists the jobs, and for each the days from
that one to today and its units, each with the command that prints its
packet. Read each unit with the command as the index prints it. Units are
independent, so each can go to a subagent.

A unit of the `hygiene` job is a topic, and its packet is `worklog dream
hygiene <unit> --since <date>`: the entries of those days, what is filed
on the topic, what was filed on it and ended in those days, and the
proposals already made about any of it or about the topic.

A `hygiene` unit is read only where what its topic describes can be
checked: a repo's where the repo is checked out, claimed or not, a
machine's on that machine, a device's where the device can be reached. A
topic with nothing of the kind to check is read on any machine, from the
store alone. A unit that cannot be checked on this machine is skipped, and
the entry the pass ends in names it with the day it is still to be read
from. The next pass that can check it starts there.

The `hygiene` job looks for a document the packet's entries left untrue,
done or built, and for two documents stating one thing. Open what a
judgment needs with `worklog show`; a packet holds no body. A fact's
`confirmed` day is no evidence that it survived an entry dated before it.
Work an entry describes as unmerged or unreleased has left no document
untrue yet. A document may also be checked against what it describes: the
machine, the device, or the repo's code, as the branch finished work lands
on holds it and not as the checkout does. A file path, a line number or a
count that the code no longer bears out is a finding, and the change to
propose is dropping it from the document, not correcting it.

For a repo's topic, the job also reads the repo's agent instructions, its
`CLAUDE.md`, its `AGENTS.md` and those in its subdirectories, as the
branch finished work lands on holds them. A finding is a statement in them
that the packet's entries or the code show to be untrue, or one that
disagrees with a document filed on the topic. A rule the repo could gain
is not one: what recurs is for the `synthesis` job.

Each finding is one proposal: `worklog new proposal --topics <topic> --job
hygiene --about <document> --summary "<the change, in one line>"
--body-file <path>`. The body holds the change in full and the evidence
for it, with the entry that shows it linked. Findings with one cause, a
rename that left several facts with an old name, are one proposal with no
`--about`, its body linking each document. A finding a proposal in the
packet already covers is raised again only with evidence that proposal did
not have, and it links the earlier one: a rejected proposal's note holds
why it was turned down.

A finding in a repo's instructions is a proposal with no `--about`. Its
summary names the file, and its body quotes the passage and gives the text
to put in its place. The pass changes nothing in the repo.

The `capture` job looks for what a session stated or settled and never
wrote to the store. Its units are the sessions of the machine the pass
runs on, since a transcript stays on the machine that ran it, so each
machine runs its own pass. `worklog dream --since <date>` lists each
session with a run on or after that day, whole, with its agent, its id,
its directory and how many of its runs were of a command that can change
the store. `worklog dream capture <session>` prints those runs as they
were typed, taking an id or the start of one. A `new followup` or `new
proposal` among them with no `--summary` only opened a draft, and stored
nothing unless a `save` of it follows.

The tool opens no transcript. Find a session's by its id among that
agent's own files, after a `worklog search` for a fact on where that agent
keeps its conversations. Skipped, and named in the entry the pass ends
in: a session whose transcript is gone, one a person never typed into, as
a subagent's is where an agent logs it under an id of its own, and the
sessions of an earlier dream pass's readers. In a session that ran a dream
pass, the pass is skipped and what the session did besides is read.

A transcript is mostly tool output. Cut it down to what the user said,
what the agent said, the user's answers to questions put to them, the last
report of each skill and subagent, and every `worklog` command with the
start of its output. Drop a repeat of what the transcript already holds,
such as a summary of earlier turns, and go back to the transcript itself
for one output when a judgment needs it.

A finding is one of three things: a change to a document that exists, work
in the store the session left undone, or a state outside the repo that was
observed and never became a fact. Left alone: a decision on its own; what
the code, a commit or the repo's own docs hold; an answer the agent gave
from recall with no source; how the session was conducted; and an item the
user dropped when it was put to them. An item the user said to record that
was never stored is work left undone. Before
calling a thing missing, `show` what the session wrote, search under each
word the thing goes by, and count what a later session wrote as stored.

A capture proposal is written as a hygiene one is, with `--job capture`,
and with `--about` only where the change is to a document that exists. For
a document that should exist, the body gives its kind, topic, name,
summary and text, and for a followup its topics and the trigger proposed.
The evidence is the session's id and the day it started, the words the
finding rests on, quoted, and each search that came up empty. A document
the session's own work left untrue is a `capture` proposal about it; one
that later work left untrue is a `hygiene` proposal.

The `synthesis` job looks for what recurs across entries and no document
states: one thing met, worked around or measured again on several
occasions. Its units are the topics `hygiene` reads, and `worklog dream
synthesis <unit> --since <date>` prints the same packet, with the
proposals of its own job.

A reader takes a packet and reads every entry in it whole, since a summary
seldom holds the thing that recurs. It writes no proposal. It returns
candidates and near-misses, each with the entries that show it and the
words it rests on, quoted. A candidate is one thing that at least three
entries on at least two days show, and a near-miss is one that fewer do.
One thing has one cause: entries that share a symptom and differ in what
caused it show several things. Entries of one piece of work on one day
are one occasion, and the entry a dream pass ended in shows nothing.
Units with few entries can share a reader, and a unit with more entries
than one reader holds is split by date.

Not a candidate: what a fact or an idea already states, which the packet's
lists and a `worklog search` under each word the thing goes by show; one
piece of work that runs over several entries; a cause that later work
removed; several different things under one heading; a figure the next
change makes stale; a decision on its own, and what follows from one a
document or the repo records; and how sessions were conducted. What the
code states in one of the places it holds for is a comment for the repo
to gain, and no candidate.

The readers' returns are then taken together, by the session running the
pass or by one subagent. It merges what two readers found and searches the
whole store for each near-miss, since the rest of a pattern may sit under
another topic or before the window. It opens the entries a candidate cites
and confirms the quoted words. Where the session's directory is claimed
for the topic, a reader and this step both check that the repo's own docs
and comments do not already hold the thing; elsewhere the proposal says
that was not checked.

What survives is a proposal each, written as a hygiene one is, with `--job
synthesis`. For a document that should exist, the body gives its kind,
topic, name, summary and text. A candidate that a document states in part
is a change `--about` that document, and so is a move for one stated under
a topic where the sessions that met it again did not look. The evidence is
each entry linked, with its quoted words, and each search that came up
empty.

A reader corrects a proposal it wrote with `checkout` and `save`.

The pass ends in an entry, as finished work does, named `dream-pass`
(`worklog new entry dream-pass`), or by a name ending in -dream-pass
where the day already has one. Its summary names the job, and it holds the
day the pass read from, the units it read and those it skipped.

## A proposal triage

A session of its own, run when the user asks. `worklog proposals` lists
what is waiting, and `worklog proposals <topic>` one topic's.

Put each proposal to the user with its evidence in the message, and those
about one document together. On a yes, make the change and then `worklog
end <proposal> accepted --by <document>`, naming the document that carried
it, with a note after `accepted` wherever the change made is not the one
proposed. On a no, `worklog end <proposal> rejected <note>` with the user's
reason as the note. One left undecided stays open. The triage ends in an
entry, as finished work does.

A change accepted for a repo's file is made there or recorded as a
followup, and the note after `accepted` says which.

## Facts and topics

A fact has a `summary` that is its claim alone, then a body: the fact as
it holds now, **Why**, and **How to apply**. It is rewritten (checkout,
save) when it changes and ended when it stops being true: `false` when it
was wrong, `moved` when another store now holds it, `superseded` when
another fact replaced it. `confirmed` is the last day it was checked:
`verify` sets it, and so does a save that changes the summary or the body.

Which store holds it:

- A repo's own docs, its README and its agent instructions, hold what a
  stranger cloning it needs. A fact that turns out to be the repo's
  business moves there and is ended here as `moved`: two stores holding
  one claim is how one goes stale.
- A fact holds what is true of its subject wherever a session runs and is
  not the repo's business: a device quirk and the setting that works
  around it, a state outside the repo that cannot be inferred from it,
  such as how a service is deployed or what an account is left at, and
  what the code and its history cannot give back, a measurement or what an
  experiment ruled out. A decision goes into a fact only as the why of
  such a state: a choice whose result the code shows is not a fact, since
  the next edit may change it.
- An entry holds what is worth having because it happened on a date. Work
  about nothing durable, a form filed, a question answered once, is an
  entry and stops there.
- An implementation plan stays out of the store, in a file that outlives
  the session, beside the code it changes: it names that code as it stood
  when the plan was written. What planning settled goes into an idea.

Writing one well:

- File a fact under the narrowest topic it is true of. A topic is what
  the work was done to: `testing` names the work, and its facts belong to
  whatever was tested.
- Verify before distilling. Turning an older record into a fact means
  checking every claim against the code first; a stale source can assert
  the opposite of the evidence it cites.
- Write what was observed and what the user said, which the code alone
  cannot give back. An inference from either is not a fact until the user
  confirms the claim, and an option that was only weighed is written as
  weighed, not as decided.
- Split a fact on lifespan, not on the document it came from. An intention
  ends when it is built; the alternatives it rejected stay true.
- Strip implementation detail from an idea, since it names code that gets
  renamed; keep it exactly for a device, where the firmware file and the
  config symbol are the fact. A fact about code names a module or a
  function and holds no file path, line number or count, each of which a
  move or an edit leaves untrue.
- Work that invalidates a fact fixes the fact in the same session, because
  the next session reads the fact, not the entry. A fact that has become
  an account of how something used to work is ended and, if worth
  keeping, an entry.

A topic's document carries the lists `part_of` and `uses`, a free body for
what to know before touching the subject at all, and a `summary`, which is
all a session in another directory sees of the topic: write it from the
subject itself, its README or what the device is, not from its facts. A
new topic's draft shows neither list; add the line.

- `part_of = ["lantern"]` makes the topic a part of `lantern`. A read of
  `lantern` covers its parts: `worklog facts lantern` returns what is
  filed on `lantern` and on everything part of it, and `ideas`, `entries`,
  `followups` and `search --topic` do the same. A session in the part
  loads `lantern` too; a session in `lantern` sees the part as counts,
  and what is due under it by name.
- `uses = ["atlas"]` makes a session in the topic load `atlas` too, and
  nothing more: a read of `atlas` does not cover the topic. A fact that
  holds for everything built on `atlas` goes under `atlas`, so each topic
  that uses it loads the fact and none carries a copy.

`worklog topics` lists every topic with its summary, what it is part
of and uses, and how much is filed on it; `worklog topics <topic>`
lists the topics directly part of one.

## Machines and claims

A machine is set up once, by the user: `worklog init` asks for the store
and the machine topic, and the user answers. Until then every command
that uses the store is refused, and `context` prints only a note saying so
and exits 0. The machine topic loads in every session on that machine;
facts about the machine go under it. A fact that holds for a topic on
this machine alone goes under a topic that is part of both. When
`context` reports that the machine topic has no summary, write one from
what the machine is (`worklog checkout <name>`, edit the draft,
`worklog save <name>`).

A claim places a topic in a directory of this machine: `worklog claim
<topic>` from inside the checkout, or `worklog claim <topic> <dir>`.
A claim covers the directory and everything under it: claim the narrowest
directory the topic's facts hold for, and a parent once when it holds
several checkouts of one topic. Several topics may claim one directory,
and all of them load there. `worklog claim <topic> --anywhere` places
a topic in no directory: it loads in a session no claimed directory
covers.

`worklog where` lists this machine's claims, each with its topic, its
directory and its id; `worklog where <topic>` shows one topic's, and
`--machine <name>` another machine's. `worklog unclaim <topic>
[<dir>]`, or with `--anywhere`, ends a claim.

## Search and recall

Before new work in a topic, find what the work touches and what was
already decided about it:

1. When the work names what is about to change, a component, a file, an
   identifier, `worklog search <term> --topic <topic>` returns the
   topics, then the facts and ideas, entries and followups, of that topic
   and its parts whose name, summary or body holds the term. The term is
   matched as written, whatever its case, so try the other words the
   thing goes by before reading an empty result as nothing decided.
2. When the work is open-ended, `worklog facts <topic>` and
   `worklog ideas <topic>` list everything in the topic, and
   `worklog entries <topic>` its entries, newest first.
3. `show` the facts and entries whose summary or matching lines bear on
   the work, for the decision taken and what was rejected.
4. `worklog followups <topic>` for open work on what is about to
   change.

Tell the user what was found that bears on the work, citing names.

- `search`, `facts`, `ideas`, `entries`, `followups`, `proposals` and
  `topics` with no topic cover the whole store, each with `--ended` for the
  ended ones too; `search` takes `--regex` to read the term as a pattern,
  and `entries` `-n <count>` for at most that many. `facts`, `ideas`,
  `followups` and `proposals` take `-n` too, and `--newest` to come by the
  day each was created, the newest first, each row leading with that day.
- A search of the whole store for a common word prints more than a tool
  returns in one piece. `search --brief` prints one line a document,
  without its matching lines, and `search -n <count>` at most that many
  of each kind, the most recently written first. A `-n`, of `search` or
  of a listing, notes on stderr how many it left out.
- `worklog log [n]` — the newest versions written anywhere in the
  store, twenty unless told, so what other machines wrote since is one
  call; `--machine <name>` for one machine's writes.
- `worklog show <target>` prints a document as it stands, then
  under `==== linked from` the live documents that link it or refer to
  it, with the entries that do counted, `--ended` for the ended ones
  too, and with `--body` its body alone;
  `worklog history <target>` prints its versions, each with an id. Given
  the start of such an id, `worklog show <id>` prints that version,
  `worklog diff <id>` what it changed, and `worklog diff <id> <id>` what
  changed between two. `show` takes several targets and prints each
  under a line naming it; one it cannot show is refused on stderr, the
  rest are still printed, and the call fails.

Answer a "what did we do about X" question by reading the matching
documents and reconstructing what changed, when and why, citing names. If
nothing matches, say so. Where a fact and an entry disagree, the fact is
current and the entry is what was true that day; report the disagreement,
since one of them is stale.

A document the user wants to read is given to them as a link into
`worklog serve`, `http://127.0.0.1:8080/doc/<target>`, the target as any
command takes it, on the address the server was started on if not that
one. When nothing answers there, offer to start it.

## Links and what the store keeps

Cross-references are `[[name]]`: `[[lantern]]`,
`[[lantern/relay-pin-is-fixed]]`, `[[2026-09-04-lamp-driver]]`, or the
start of an id for a followup. A fact is linked with its topic, from
inside that topic too. A link is resolved when its document is saved and
follows its target through a rename; one written before its target exists
resolves once the target is stored. Link to say where something was
decided, not instead of saying it here. Only an entry or a proposal may
link an ended document. A link inside a code span is quoted, not made.
Never delete a link because it failed to resolve: the target may be alive
under another name or on a machine that has not synced.

`worklog check` prints each problem, then each notice with `notice:`
before it, then the counts of problems, notices and forks, and exits 1 on
a problem. A problem is what a write would have refused: a field naming a
document that is missing or of another kind, a topic, a fact, a
followup, a proposal or a claim naming an ended topic, a name two
documents hold, a topic made part of itself, a file that does not read. A
notice never changes the exit code: a link from a topic, a fact or a
followup that leads nowhere or to an ended document, which means the
linking document has gone stale; an open proposal about an ended
document; a version a newer binary wrote; documents of a kind this binary
does not know; a claim whose directory is under the home directory and
not stored that way. An entry's links and a proposal's are citations and
are not checked.

A notice that a document links an ended one is a question about the
linking document. Read the document whole, with the target and what
ended it, and decide one of two things. It is over too: end it with the
reason that fits, as an idea is `built` once the designs it rests on are,
or a fact `superseded` or `false`. Or it still holds:
rewrite what the ending made untrue, and where a sentence only cites the
target, point it at what the target became, the entry that built it or
the fact that replaced it, or, where nothing replaced it, a new fact
holding what this document needs from it. Removing or rewording the link
so the notice goes away, with the document unread, decides nothing.

A fork is a document with two or more current versions, written on
different machines before they synced. `worklog forks` lists each
with its versions, and `show` prints them all. `worklog resolve
<target>` opens a draft over every one of them, holding the text of one,
and prints it on stderr as `checkout` does; `worklog diff <target>`
shows that draft against each in turn, with `no changes` under one it
equals. Edit the draft into what should stand and `save`; where the
versions disagree on substance, put the choice to the user. A forked
document takes no other change until resolved. Neither does one holding
a version this binary cannot read: report it and leave it.

`worklog drafts` lists the drafts open on this machine, this session's
and any other's: a draft is the session's that opened it. Each line says
whose it is, `this session`, another session's or `no session`, and how
long ago it was last touched. Save or discard only a draft this session
opened. Report the rest and leave them: one another session touched
recently is that session's until shown otherwise, and one that is
plainly abandoned is put to the user, who says whether it is finished or
dropped. A line saying `does not read` is a draft whose files no longer
read, whoever opened it: put it to the user, and `worklog discard <id>`
removes it.
