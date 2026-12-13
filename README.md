# deadhop qc

Quality gates shared by the deadhop repositories. The first one scores the
Markdown prose of a repository with [slop-guard](https://github.com/nwyin/slop-guard-rs)
and fails the build when the score drops below the minimum the repository sets
for itself.

slop-guard looks for the habits of machine-written English. It flags stock words
such as `crucial` and `delve`, `X, not Y` contrast pairs, lists of bold terms
each followed by an explanation, pages that are mostly bullets, too many
elaboration colons, and phrases repeated across a page. Each finding costs
points, and the score falls as findings get denser. A page scores between 0 and
100, and 80 or more is the band slop-guard calls clean.

## Using it in a repository

Add a `qc.toml` at the root of the repository.

```toml
[prose]
min_score = 80        # the pooled score of every scored file
file_min_score = 70   # optional: the lowest score one file may have
file_min_words = 150  # files shorter than this are left out of that floor
include = ["**/*.md"] # the default
exclude = ["CHANGELOG.md"]

# A finding kept on purpose. The text is removed from that file before it is
# scored, and qc fails if the text is no longer there.
[[prose.allow]]
path = "docs/design.md"
text = "seen, not paid"
reason = "The difference between the two states is the point of the sentence."

# A structural finding kept on purpose, by the name qc prints for it. Its
# penalty stops counting in that file only.
[[prose.allow]]
path = "docs/deployment.md"
finding = "bullet_density"
reason = "A checklist to tick off before the first payment."
```

An allowance names either `text` or `finding`. A finding is one of the
patterns about a page's shape: `bullet_density`, `excessive_bullets`,
`bold_bullet_list`, `bold_header_explanation`, `blockquote_density`,
`colon_density`, `em_dash_density`, `horizontal_rules` or `monotonous_rhythm`.
A word or a sentence (a stock word, a contrast pair, a triad) is allowed only by
its text.

Then add a job to the repository's CI.

```yaml
  prose:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v5
      - uses: deadhop/qc@v0.2.0
```

The action builds qc with the runner's Rust toolchain on its first run and
caches the binary after that. Pin a tag. A new qc release can change every
score, because it can bring a new slop-guard version or a different way of
reading Markdown, so each repository moves to it in its own pull request.

## Running it locally

```sh
cargo install --locked --git https://github.com/deadhop/qc --tag v0.2.0
qc prose            # the gate, as CI runs it
qc prose --all      # the same, listing every file
qc prose README.md  # every finding in one file, without the gate
```

Run it from the root of the repository. It reads the files git tracks, plus
untracked files that are not ignored, so a new page counts before it is
committed. It prints the pooled score, then each file below 80 with its
findings, and exits with 1 when the gate fails. `--json` gives the same report
for other tools.

## How the score is made

qc reduces each Markdown file to the text a reader reads before slop-guard
sees it. Front matter, fenced code, tables, HTML comments and tags, images,
URLs and link reference definitions are dropped. A link keeps its text, and
each inline code span becomes one numbered word, so a sentence keeps its
length while the code's punctuation no longer counts as prose. Lines wrapped
inside a paragraph, list item or quote are joined, so the bullet and quote
rules count blocks and the wrap width of the source makes no difference.
Headings, bullets, bold and quotes stay, because several rules are about
structure.

slop-guard then scores each file. The pooled score reads all the files as one
text. It adds up their weighted findings and their words and applies
slop-guard's own formula to the totals, so a long page weighs more than a short
one and a single finding in a 60-word file cannot sink a repository. The file
floor catches the opposite case of one bad page hidden in a large repository.

slop-guard is pinned to an exact version. A finding kept on purpose goes in
`[[prose.allow]]` with its reason, where a reviewer can read it. An allowance
covers one text or one page-level pattern in one file, and no rule is switched
off for a whole repository.

## Development

```sh
just check    # rustfmt, clippy, tests, then the prose gate on this README
```

## License

MIT
