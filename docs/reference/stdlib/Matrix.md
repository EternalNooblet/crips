# Matrix

Source: [`lib/Matrix.crips`](../../../lib/Matrix.crips) · [Reference index](../README.md)

Dense row-major floating-point matrices and basic linear algebra helpers.

## Exports

`Matrix`, `matrix-new`, `matrix-identity`, `matrix-get`, `matrix-add`, `matrix-transpose`, `matrix-multiply`, `matrix-determinant`, `matrix-trace`, `matrix-equal?`

## `Matrix`

```crips
(blueprint Matrix (rows Int) (cols Int) (data (List Float)))
```

Matrix record with dimensions `rows` and `cols` and row-major `data`. `matrix-get` and other operations expect `data` to contain at least `rows * cols` elements; malformed records are not prevented at construction.

## `matrix-new`

```crips
(cane matrix-new ((rows Int) (cols Int) (data (view (List Float)))) -> Matrix)
```

Creates a matrix with the given dimensions and a copy of `data`. The length of `data` is not checked, so callers must provide the intended storage.

## `matrix-identity`

```crips
(cane matrix-identity ((n Int)) -> Matrix)
```

Returns the `n` by `n` identity matrix with `1.0` on the diagonal and `0.0` elsewhere.

## `matrix-get`

```crips
(cane matrix-get ((m (view Matrix)) (r Int) (c Int)) -> Float)
```

Returns the element at row `r`, column `c`. Out-of-range coordinates or an index beyond the stored data return `0.0` rather than failing.

## `matrix-add`

```crips
(cane matrix-add ((a (view Matrix)) (b (view Matrix))) -> (Outcome Matrix Problem))
```

Returns the element-wise sum of two matrices. Returns `Err` when dimensions differ or either data list is too short; extra trailing data beyond the declared dimensions is ignored.

## `matrix-transpose`

```crips
(cane matrix-transpose ((m (view Matrix))) -> Matrix)
```

Returns the transposed matrix. It does not validate dimensions or data length.

## `matrix-multiply`

```crips
(cane matrix-multiply ((a (view Matrix)) (b (view Matrix))) -> (Outcome Matrix Problem))
```

Returns the matrix product `a * b`. Returns `Err` when `a.cols != b.rows` or either data list is too short. Extra trailing data is ignored.

## `matrix-determinant`

```crips
(cane matrix-determinant ((m (view Matrix))) -> (Outcome Float Problem))
```

Returns the determinant of a square matrix of size 1, 2, or 3. Other shapes or short data return `Err`.

## `matrix-trace`

```crips
(cane matrix-trace ((m (view Matrix))) -> (Outcome Float Problem))
```

Returns the sum of the diagonal entries. Non-square matrices or short data return `Err`.

## `matrix-equal?`

```crips
(cane matrix-equal? ((a (view Matrix)) (b (view Matrix))) -> Bool)
```

Returns `true` when both matrices have equal dimensions, sufficient data, and every element differs by at most `1e-9` in absolute value. Extra trailing data is ignored. Malformed or differently sized matrices return `false`.
