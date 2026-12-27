# Path

Source: [`lib/Path.crips`](../../../lib/Path.crips) · [Reference index](../README.md)

Pure textual POSIX-style path helpers. They use only `/` as a separator and never touch the filesystem, collapse repeated slashes, resolve `.` or `..`, or treat `\` specially. Inputs are borrowed views; returned texts are newly allocated values.

## Exports

`join`, `basename`, `dirname`

## `join`

```crips
(cane join ((a (view Text)) (b (view Text))) -> Text)
```

Concatenates `a` and `b` as a path. If either side is empty, returns the other unchanged. Otherwise inserts a single `/` only when `a` does not already end in `/`; `b` is appended verbatim, so a leading `/` in `b` is not collapsed (for example `join "a" "/b"` yields `"a//b"`). Performs no normalization or validation and never fails.

## `basename`

```crips
(cane basename ((p (view Text))) -> Text)
```

Returns the text after the last `/` in `p`. If `p` contains no `/`, returns all of `p`; an empty input yields `""`. A trailing `/` therefore yields `""`, including for `"/"`. Backslashes are ordinary characters and never split a path.

## `dirname`

```crips
(cane dirname ((p (view Text))) -> Text)
```

Returns the text before the last `/` in `p`. Returns `""` when there is no `/`; returns `"/"` when the last slash is at index 0 (for example `"/a"` and `"/"`); otherwise returns the prefix without the last slash (for example `"a/b"` yields `"a"`, `"a/"` yields `"a"`, and `"a//b"` yields `"a/"`). It does not normalize or resolve `.`/`..` and never fails.
