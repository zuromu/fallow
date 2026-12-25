### Fixed

- **`fallow report --from` keeps the groups of a grouped bare run.** The JSON
  of `fallow --group-by <mode>` now records the mode in a root `grouped_by`
  field, so the saved Markdown groups the dead-code findings like the direct
  run. The other formats of a bare run stay flat, as before.
  (Closes [#7481](https://github.com/fallow-rs/fallow/issues/7481))
