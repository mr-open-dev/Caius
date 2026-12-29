# Third-party code

No source was copied from other projects. These are the libraries the new crates build on, with the licences they state.

| Library | Job | Licence |
|---|---|---|
| Blitz 0.3.0-beta.6 (`blitz-dom`, `blitz-html`, `blitz-paint`) | Puts the page together | MIT or Apache-2.0 |
| Stylo 0.24 | CSS | MPL-2.0 |
| html5ever | HTML parser | MIT or Apache-2.0 |
| Taffy, Parley, Vello CPU | Layout, text, painting | MIT, Apache-2.0 or MIT, Apache-2.0 or MIT |
| Boa 0.22 | JavaScript | Unlicense or MIT |
| ureq, rustls, ring | HTTPS | MIT or Apache-2.0; Apache-2.0, ISC or MIT; Apache-2.0 and ISC |
| winit, softbuffer | Window | Apache-2.0; MIT or Apache-2.0 |
| ignore | Reads folders, respects `.gitignore` | Unlicense or MIT |
| mimalloc | Gives memory back to the system sooner | MIT |
| Leptos | Interface | MIT |

Stylo is under MPL-2.0. That is fine for an MIT program as long as changes to Stylo's own files stay public; there are none.

Blitz and Boa have to agree on the ICU crates. Blitz beta.6 with Boa 0.22 does; Blitz beta.7 and beta.8 need a newer Boa than 0.22.

`src/dom.js` in `caius-browse` is our own small version of the browser interfaces that scripts expect.

## Ideas

- **GitDiagram** (MIT): few parts, and arrows checked against the code.
- **Graphify** (MIT): every link says whether it was read or inferred.
- **aider** (Apache-2.0): importance of files computed from their links.

## Fonts and icons in the preview

Google Sans, Inter, Source Serif 4 and JetBrains Mono, all under the SIL Open Font License 1.1, reduced to Latin characters. The licences are in `apps/caius-lab/assets/licenses`. Icons are from Lucide, ISC licence.
