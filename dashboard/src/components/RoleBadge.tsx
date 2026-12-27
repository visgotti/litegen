/** A role, in its color: the one badge the menu, Account and the people pages show. */
export default function RoleBadge({ role }: { role: string }) {
  return <span className={`role-badge ${role}`}>{role}</span>;
}
