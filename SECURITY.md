# Security policy

## Supported versions

Only the latest published release of `oxmgr-sdk` receives security fixes. Older versions are not
patched, so upgrade to the latest release before reporting an issue.

| Version | Supported |
| --- | --- |
| 0.1.x | Yes |

## Reporting a vulnerability

**Do not report vulnerabilities in a public place:** no GitHub issue, pull request, discussion or
shared chat channel.

Report them privately by e-mail to the maintainer of
[`Vladimir-Urik/oxmgr-sdk-rs`](https://github.com/Vladimir-Urik/oxmgr-sdk-rs):

| Name | E-mail | GitHub |
| --- | --- | --- |
| Vladimír Urík | [vladimir.urik@empellio.com](mailto:vladimir.urik@empellio.com) | [@Vladimir-Urik](https://github.com/Vladimir-Urik) |

Include in the report:

- what is affected (module, function, crate version or commit),
- steps to reproduce or a proof of concept,
- the impact you expect and who could exploit it.

You get an acknowledgment within 5 business days and status updates at least weekly until the
report is resolved. Please keep the details private for up to 90 days or until a fix is released,
whichever comes first. Vulnerabilities in the daemon itself belong to
[`Vladimir-Urik/OxMgr`](https://github.com/Vladimir-Urik/OxMgr/blob/master/SECURITY.md) and follow
the same process.

## Handling secrets

Never paste an IPC key (`daemon.key`), dashboard password, webhook secret or personal data into a
report, issue or commit. If a key was exposed, say so in the report, delete `daemon.key` and
restart the daemon to generate a new one.
