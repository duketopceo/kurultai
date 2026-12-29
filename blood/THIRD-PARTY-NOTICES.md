# Third-party notices

This branch includes one adapted third-party source file. No other third-party project has been copied into this repository.

## BloodDB vector cosine kernel

- Project: [0xkernveil/BloodDB](https://github.com/0xkernveil/BloodDB)
- Source file: [`src/vector_math.blood`](https://github.com/0xkernveil/BloodDB/blob/341635f144fa0049bc76859ac5d7e3eca64678c3/src/vector_math.blood)
- Upstream revision: `341635f144fa0049bc76859ac5d7e3eca64678c3`
- Local location: `blood/main.blood` (functions `component`, `cosine_ratio`, `wide_cosine`, `query_energy`, `cosine_and_energy`, `cosine`, `cosine_known`, `cosine_kernel`)
- Changes: removed the upstream `namespace blooddb` declaration, added attribution comments, and exposed the pure kernel through the Kurultai `vector_cosine` JSON operation. The algorithm and numerical behavior are unchanged.
- License: MIT

```text
MIT License

Copyright (c) 2026 0xkernveil

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Not copied

- [context-dot-dev/blood-browser](https://github.com/context-dot-dev/blood-browser): MIT, not copied.
- [davidfowl/wirelab](https://github.com/davidfowl/wirelab): no license grant found, not copied.
- [UrosNikolic/bloodql](https://github.com/UrosNikolic/bloodql): MIT, reference only, not copied.

See [`ECOSYSTEM.md`](ECOSYSTEM.md) for the evaluation and rejection reasons.
