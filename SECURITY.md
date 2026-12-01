# Security

## Report a problem privately

If you find a security problem in und, please do not open a public issue.
Report it privately instead:

1. Open the [Security tab](https://github.com/bayshores/und/security) of this repository.
2. Click **Report a vulnerability**.
3. Say what the problem is, how to make it happen, and which version or commit you used.

Only the maintainers see the report. You get an answer on the same page.

## Supported versions

und has no release yet. Fixes go into the `main` branch. Once there are
releases, the newest one gets security fixes.

## What und does with your code

und reads the project you point it at and saves its data in a `.und` folder
inside that project. The scan runs on your computer and sends nothing over
the network. The map page (`und serve`) listens only on this computer
(127.0.0.1), so other machines cannot open it. The optional AI descriptions are written only when you ask for
them, through the coding agent you choose.
