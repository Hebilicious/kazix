# Pull requests

Open the pull request against `main` with
`gh pr create --base main --head <branch>`, ready rather than draft. In a
stack, each pull request is based on the branch below it:
`gh pr create --base <branch below> --head <branch>`.

**Title.** A short imperative sentence naming the change a user or maintainer
would notice, as in `Report two canon facts that contradict each other`.

Write the body with `$pr`, and the title and body with `$unslop`.
