# Accessibility

We want invntr.dev, the registry pages at instruments.invntr.dev, and Invntr's command line to be
usable by everyone, including people using screen readers, keyboards only, high zoom or reduced
motion.

## What we aim for

- Pages work by keyboard alone, with a visible focus indicator and a skip link, and respect the
  system setting for reduced motion.
- Text has sufficient contrast in light and dark themes; the site follows the system colour scheme.
- Figures are inline SVG with a title and a text description; numbers shown in figures are also
  in the page text or in a downloadable CSV.
- Pages work at phone width and at 200 % zoom without horizontal scrolling.
- Command-line output is plain text and JSON, readable by screen readers and other tools.

## Known limitations

- The site has **not had a formal accessibility audit** (for example against WCAG 2.2 AA). The
  points above are design goals, checked by hand, not certified.
- Receipt drawers on the papers pages and some interactive figures have not been tested with
  screen readers.
- Some long tables are wide and scroll sideways on small screens.

## Reporting a barrier

Open an issue with the label `accessibility`: the page or command, what you were trying to do,
and the assistive technology and browser you used. If you prefer not to post publicly, contact
the maintainer, `yashodhanmohan` on GitHub. We aim to reply within 7 days.
