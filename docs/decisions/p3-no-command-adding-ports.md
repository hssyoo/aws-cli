# P3. Commands a customization adds are not ported

**Context.** Some CLI customizations add commands to a service (`logs tail`,
`eks update-kubeconfig`) or replace a modeled one. Their presence used to
keep the whole service on Python.

**Decision.** Cover such initializers so the service's untouched modeled
operations run natively. The commands they add stay on Python, and a
modeled command they replace or alter stays refused natively, each named in
its coverage row.

**Consequences.** Porting an added command is a separate decision, made per
command when a native slot for hand-written commands exists.
