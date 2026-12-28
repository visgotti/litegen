import type { Role } from './permissions';
import { MAY } from './roles';

/** A role, in its colour, with what it may do in its title: the one badge the page's head, Account and the people pages show. */
export default function RoleBadge({ role }: { role: string }) {
  return <span className={`badge role ${role}`} title={MAY[role as Role]}>{role}</span>;
}
