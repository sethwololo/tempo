# Notes

One file per subject (`descriptors.md`, `pe-loading.md`, ...). Each fact the code relies on is
written here, in our own words, **before** the code that uses it, together with its source:

- **Public:** a link to the public document, header or issue that states it.
- **Observed:** what was run, what was recorded and what was seen, precise enough to repeat
  (for example: "recorded the 32 bytes the title writes at descriptor creation for a known
  2048x2048 BC7 texture; dword 2 bits 0-13 held 2047").
- **Measured:** the measurement, the machine and the numbers.

A fact without a source does not go here; see CLAUDE.md, "Provenance".

Template:

```markdown
## <the fact, as one sentence>

Source: public | observed | measured — <link or method>
Used by: <crate::item>
```
