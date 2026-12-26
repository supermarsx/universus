# Languages and accessibility

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). Everything here applies to the player site and the admin site. The test of each requirement is in [requirement-tests.md](requirement-tests.md). Much of this file is not built yet; see [section 8 of spec.md](spec.md#8-where-the-program-differs).

## 1. Languages

- **I18-001** [UD1, CC] Both sites, emails, SMS and game terms are available in pt-PT, en-US, es-ES, fr-FR, de-DE and it-IT. The user named pt-PT and en-US; the other four are the coordinator's choice.
- **I18-002** [OLD] All text a person reads comes from the translation layer: labels, errors, tooltips, notifications, alternative text and ARIA labels.
- **I18-003** [PLAN] Texts are stored in `crates/app-web-frontend/locales/<language>/<area>.json`, one file per page area. They are compiled into the program.
- **I18-004** [OLD] A missing text falls back to en-US, and the program logs at its start how many are missing for each language. It never shows a raw key.
- **I18-005** [PLAN] CI fails on a text written directly in a page, a missing key, an unused key or placeholders that differ between languages. (Unused keys are `NEW`.)
- **I18-006** [OLD, PLAN] Plurals follow each language's rules. Texts are written so that they need no variants for gender or context.
- **I18-007** [OLD] Dates, times, numbers and currencies follow the locale. Times are shown in the player's time zone, with server time available.
- **I18-008** [OLD] A language switcher is on every page, usable by keyboard and screen reader, and names each language in that language.
- **I18-009** [OLD, NEW] The choice is saved in a cookie and in the account. Without a choice, the browser's language decides, then en-US.
- **I18-010** [PLAN] One glossary fixes the game terms per language, so that a building or ship has one name everywhere.
- **I18-011** [PLAN] pt-PT uses European Portuguese, checked against a word list of forms to avoid.
- **I18-012** [CC] Machine-written translations are marked as awaiting native review in the release notes. A person's review is recorded per language and area.
- **I18-013** [PLAN] In German and Portuguese no page shows clipped or overlapping text.
- **I18-014** [OLD] The layout uses logical start and end, so that a right-to-left language can be added without new pages. None is shipped now.
- **I18-015** [OLD] Adding a language needs only new text files, an entry in the list of languages of each program that has texts, and its plural forms in the test.
- **I18-016** [NEW] API errors carry a stable code. The site translates the code; the server's text is a fallback.
- **I18-017** [OLD] The way to add and review texts is documented for developers and translators.
- **I18-018** [OLD] Text by players is never translated automatically, and is marked with `dir="auto"`.
- **I18-019** [CC, NEW] The switcher is one compact button with a sign and the short name of the present language, such as "PT". It opens a list with each language in its own name and marks the present one; on a phone the list is a sheet from below with targets of at least 44 pixels. Arrow keys, Home, End, first letters and Escape work in it. Opening it moves nothing else on the page, and it shows no flags. On the player site it works without scripts.
- **I18-020** [CC, NEW] A new language loads the same page again, so that no text, title or number format of the old one is left, and other open windows of the same site follow. On the player site the place on the page and typed text are kept over this one load in the storage of the tab and then deleted. Passwords and codes, and anything typed on pages about the account or the shop, are never kept; a window that would lose such text asks before it follows. The admin site stores nothing in the browser, so typed text is lost there, and its other windows always ask.

## 2. Accessibility

The target is a technical standard. Whether an accessibility law applies needs **legal advice**.

- **A11-001** [D18, OLD] Every page in both sites meets [WCAG 2.1](https://www.w3.org/TR/WCAG21/) level AA. This replaces the sentence in the old main text that accessibility was "not a primary focus".
- **A11-002** [OLD] Everything works by keyboard, in a sensible order, with a visible focus and a skip link.
- **A11-003** [PLAN] The main journey (register, build, research, launch, read a report, trade, chat) works by keyboard only.
- **A11-004** [OLD] Images have alternative text or are marked as decoration.
- **A11-005** [OLD] Text contrast is at least 4.5 to 1, large text and controls 3 to 1, in every theme.
- **A11-006** [OLD] Each field has a label. Errors are in text, tied to the field and announced.
- **A11-007** [OLD] Dialogs hold the focus, close with Escape and return the focus.
- **A11-008** [OLD, NEW] Changes are announced politely. A countdown is not announced every second, and an incoming attack is announced at once.
- **A11-009** [PLAN] Pages work at 320 pixels wide and at 200% zoom without loss of content.
- **A11-010** [PLAN] The galaxy map, charts and battle viewer have an equivalent as list, table or text.
- **A11-011** [NEW] Colour is never the only sign. Movement respects the reduced-motion setting, and nothing flashes more than three times a second.
- **A11-012** [NEW] A page that signs out after a time warns two minutes before and lets the person continue.
- **A11-013** [NEW] Custom CSS is the player's own choice and is outside A11-001. The default themes are inside.
- **A11-014** [NEW] Touch targets are at least 24 by 24 pixels.
- **A11-020** [CC, NEW] Both sites have one kind of tooltip in their own look. It opens after a short delay with the pointer, at once with the keyboard focus, and by a tap on a sign or a long press on a control, whose normal tap keeps its meaning.
- **A11-021** [CC, NEW] A tooltip meets WCAG 1.4.13: it stays while the pointer is on it, closes with Escape before anything else does, never covers what it explains, and stays inside the window at 400% zoom and in dialogs. It is tied to its element with `aria-describedby`.
- **A11-022** [CC, NEW] Nothing essential is only in a tooltip.
- **A11-023** [CC, NEW] A button that is refused for a reason the player can act on stays reachable by keyboard and tells the reason. It carries out nothing, however it is pressed.
- **A11-024** [CC, NEW] A tooltip shows only figures the page has from the server, or figures that run on from them. It asks the server nothing, takes every text as text, and leaves nothing in the page after it closes. The resources in the bar show there the amount, production by source and use, storage, when it is full or empty, and what one attack leaves at least.

## 3. Checks

- **A11-015** [OLD, PLAN] CI runs axe on every page and theme on each push and pull request, and fails on any finding.
- **A11-016** [OLD] CI fails if a language or accessibility check fails or is skipped.
- **A11-017** [OLD] A person tests the main journeys with a screen reader, by keyboard and with a colour-blindness simulation before release. If nobody has done so, the release notes say so.
- **A11-018** [OLD] Page pictures are compared in German, Portuguese and English.
- **A11-019** [OLD] The rules for developers are documented, the audit is repeated for each release, and players can report a barrier from every page.

## Developer and release checklist

Use this checklist for every release and whenever a shared control changes.

1. Give each view one primary heading. Use native buttons, links and labelled inputs. Preserve logical source order and visible keyboard focus. Return focus to the opener after closing a dialog. Keep headers and the fixed footer clear of focused controls.
2. Expose status messages to assistive technology without moving focus. Connect field errors to inputs and describe the remedy. Convey every state using words or a shape as well as colour. Keep a text or table equivalent beside charts, battle replays and maps.
3. Disable nonessential motion under reduced motion, including outgoing transitions. Keep effects below three flashes per second. Verify the animation control works with a keyboard and persists across navigation.
4. Test signup, sign-in, planet management, a fleet order, battle reports, chat, payment review and settings from 320 CSS pixels upward. Repeat at 200% zoom, in high contrast and with long translations. Check that the barrier-report link can be reached from every page.
5. Run the browser checks with axe enabled. Separately complete the same journeys with only a keyboard, with a screen reader and with a colour-vision simulator. Check focus changes, announcement order, tooltips, validation, cancellation and reconnection.
6. Record revision, browser, viewport, operating system, assistive technology and versions, operator, date, findings and retest outcome in the release evidence. List unperformed manual checks in the release notes. Keep a failing item open until it has been retested.
