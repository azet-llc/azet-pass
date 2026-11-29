// Password check: leaked, weak, reused and old passwords, worst first. Strength and leaks come from the SDK, the same engine
// the phone apps use. For leaks only the first 5 characters of a password's SHA-1 leave here (Have I Been Pwned range API).
const YEAR = 365 * 864e5;
export async function passwordHealth(v) {
  const logins = v.list.filter((i) => i.type?.login).slice(0, 2000);
  const views = (await Promise.all(logins.map((i) => v.view(i.id).catch(() => null)))).filter((c) => c?.login?.password);
  const risk = v.client.vault().cipher_risk();
  const details = views.map((c) => ({ id: c.id, password: c.login.password, username: v.account.email }));
  const found = await risk.compute_risk(details, { passwordMap: risk.password_reuse_map(details), checkExposed: true });
  const byId = new Map(found.map((r) => [r.id, r]));
  const rows = views.map((c) => {
    const r = byId.get(c.id), age = Date.now() - Date.parse(c.login.passwordRevisionDate || c.revisionDate);
    return { id: c.id, name: c.name, leaked: r?.exposed_result?.type === "Found" && r.exposed_result.value > 0, weak: r?.password_strength < 2, reused: r?.reuse_count > 1, old: age > YEAR };
  }).filter((r) => r.leaked || r.weak || r.reused || r.old);
  const score = (r) => r.leaked + r.weak + r.reused + r.old, count = (k) => rows.filter((r) => r[k]).length;
  rows.sort((a, b) => score(b) - score(a));
  return { checked: views.length, leaked: count("leaked"), weak: count("weak"), reused: count("reused"), old: count("old"), rows };
}
