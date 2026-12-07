# App icon

`toolbox_3d.png` is "Toolbox" (3D style) from **Microsoft Fluent Emoji**,
https://github.com/microsoft/fluentui-emoji (`assets/Toolbox/3D/toolbox_3d.png`), downloaded 2026-12-07,
SHA-256 `904E3E9B5E16BFD6473EA1303AC6A60B2100EBB2078CCFCFE4EA7598BFD21052`. Used unchanged.

`../AppHub.ico` is built from it (16, 24, 32, 48 px scaled + the 256 px original) with
`tools/icons/make-app-ico.ps1 -Source app/icon/toolbox_3d.png`, and embedded as resource 1 by `app/build.rs`
(`AppHub.rc`, via the `embed-resource` build dependency).

## Licence (MIT, from the repository's LICENSE file)

```text
MIT License

    Copyright (c) Microsoft Corporation.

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
    SOFTWARE
```
