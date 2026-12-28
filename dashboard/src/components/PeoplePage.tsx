import { useState, type FormEvent } from 'react';
import type { InviteResponse, PasswordResetLink } from '@litegen/sdk';
import { useTenant } from '../context/tenant';
import { whenText } from '../dates';
import { codeOf } from '../errors';
import { useAction } from '../hooks/useAction';
import { useLoad } from '../hooks/useLoad';
import { client } from '../sdk-client';
import ErrorBanner from './ErrorBanner';
import Field from './Field';
import Modal from './Modal';
import OneTimeLinkPanel from './OneTimeLinkPanel';
import PageHead from './PageHead';
import PendingInvitations from './PendingInvitations';
import RoleBadge from './RoleBadge';
import Table, { type Column } from './Table';
import { useConfirm, type Question } from './confirm';
import { outranks, type Role } from './permissions';
import { MAY } from './roles';

export interface Person { id: string; email: string; role: string }

/** Something to do to a person, beside changing their role and making them a reset link. */
export interface PersonAction<P> {
  label: string;
  testid: (p: P) => string;
  tone?: 'btn-danger' | 'btn-handover' | 'btn-restore';
  offered: (p: P) => boolean;
  /** Asked first, when it can't be undone. */
  ask?: (p: P) => Question;
  run: (p: P) => Promise<unknown>;
  done: (p: P) => string;
}

interface Props<P extends Person> {
  /** Whose list it is, and what being on it means. */
  about: string;
  /** One of them: "member", "user". Test ids start with it. */
  one: 'member' | 'user';
  list: (signal: AbortSignal) => Promise<P[]>;
  /** The columns between the role and the buttons. */
  columns?: Array<Column<P>>;
  /** Each of these only where whoever is signed in may do it at all. */
  invite?: (who: { email: string; role: Role }) => Promise<InviteResponse>;
  setRole?: (id: string, role: Role) => Promise<unknown>;
  /** Where whoever may change a role may put an address right as well. */
  setEmail?: (id: string, email: string) => Promise<unknown>;
  /** Whom to offer a password reset link for. */
  mayReset: (p: P) => boolean;
  actions: Array<PersonAction<P>>;
}

const named = (role: string) => role.charAt(0).toUpperCase() + role.slice(1);

/** People with a role: who they are, inviting more, and what may be done to each. Members and Users are this one page. */
export default function PeoplePage<P extends Person>({ about, one, list, columns = [], invite, setRole, setEmail, mayReset, actions }: Props<P>) {
  const { who, user, activeOrg } = useTenant();
  const people = useLoad('people', list);
  const change = useAction();
  // The change to try again, when all that was wrong with it is that somebody
  // else changed the same person at the same moment.
  const [again, setAgain] = useState<(() => void) | null>(null);
  const confirm = useConfirm();
  const [inviting, setInviting] = useState(false);
  // Bumped after an invitation is made, so that the pending ones are read again.
  const [invited, setInvited] = useState(0);
  const [editing, setEditing] = useState<{ id: string; role: string; email: string } | null>(null);
  const [resetLink, setResetLink] = useState<PasswordResetLink | null>(null);
  const below = outranks(who);

  const act = async (on: string, run: () => Promise<unknown>, done: string) => {
    setAgain(null);
    const ok = await change.run(async () => {
      try {
        await run();
      } catch (e) {
        if (codeOf(e) === 'changed_meanwhile') setAgain(() => () => void act(on, run, done));
        throw e;
      }
    }, { done, on });
    if (ok) setEditing(e => (e?.id === on ? null : e));
    // After a refusal too: the list it was made from may be out of date.
    people.reload();
  };
  /** What was changed of the person, and nothing else: a new address ends their sign-ins. */
  const saveEdit = (p: P, { role, email }: { role: string; email: string }) => {
    const address = email.trim();
    const moved = setEmail && address !== p.email;
    const done = [role !== p.role && `${address} is ${role} now`, moved && `${p.email} signs in as ${address} now`].filter(Boolean).join('; ');
    if (!done) return setEditing(null);
    void act(p.id, async () => {
      if (moved) await setEmail(p.id, address);
      if (role !== p.role) await setRole!(p.id, role as Role);
    }, done);
  };
  const press = async (a: PersonAction<P>, p: P) => {
    if (a.ask && !(await confirm(a.ask(p)))) return;
    void act(p.id, () => a.run(p), a.done(p));
  };

  const formOf = (p: P) => `${one}-edit-form-${p.id}`;
  return (
    <div>
      <PageHead about={about}>
        {invite && <button type="button" className="btn btn-primary" data-testid={`${one}s-invite-btn`} onClick={() => setInviting(true)}>Invite {one}</button>}
      </PageHead>
      <ErrorBanner error={people.error} testid="people-error" onRetry={people.reload} />
      <ErrorBanner intoView error={change.error} testid="person-error" onRetry={again ?? undefined} />
      {people.loading && <div className="loading">Loading {one}s…</div>}
      {people.data && (
        <Table stacks testid={`${one}s-table`} rows={people.data} idOf={p => p.id} rowTestid={p => `${one}-row-${p.email}`} empty={`No ${one}s yet.`}
          columns={[
            {
              head: 'Email',
              cell: p => (editing?.id === p.id && setEmail ? (
                <input className="input" type="email" form={formOf(p)} aria-label={`Email of ${p.email}`} data-testid={`${one}-edit-email-${p.email}`} value={editing.email} onChange={e => setEditing({ ...editing, email: e.target.value })} required />
              ) : p.email),
            },
            {
              head: 'Role',
              cell: p => (editing?.id === p.id ? (
                <form id={formOf(p)} className="row-actions" onSubmit={e => { e.preventDefault(); saveEdit(p, editing); }}>
                  <select className="input" aria-label={`Role of ${p.email}`} data-testid={`${one}-edit-role-${p.email}`} autoFocus value={editing.role} onChange={e => setEditing({ ...editing, role: e.target.value })}>
                    {below.map(r => <option key={r} value={r}>{named(r)}</option>)}
                  </select>
                  <button type="submit" className="btn btn-primary btn-small" data-testid={`${one}-edit-save-${p.email}`} disabled={change.busy}>Save</button>
                  <button type="button" className="btn btn-small" onClick={() => setEditing(null)}>Cancel</button>
                  <span className="muted small" data-testid={`${one}-edit-may-${p.email}`}>{MAY[editing.role as Role]}</span>
                </form>
              ) : (
                <span data-testid={`${one}-role-${p.email}`}><RoleBadge role={p.role} /></span>
              )),
            },
            ...columns,
            {
              head: 'Actions',
              acts: true,
              cell: p => (
                <div className="row-actions">
                  {setRole !== undefined && p.id !== user?.id && below.includes(p.role) && editing?.id !== p.id && (
                    <button type="button" className="btn btn-small" data-testid={`${one}-edit-${p.email}`} onClick={() => setEditing({ id: p.id, role: p.role, email: p.email })}>{setEmail ? 'Edit' : 'Edit role'}</button>
                  )}
                  {p.id !== user?.id && mayReset(p) && (
                    <button type="button" className="btn btn-small" data-testid={`${one}-reset-password-${p.email}`} title={`Make a link that sets a new password for ${p.email}`} disabled={change.busy}
                      onClick={() => void change.run(async () => setResetLink(await client.users.passwordResetLink(p.id)), { on: p.id })}>
                      Reset password
                    </button>
                  )}
                  {actions.filter(a => a.offered(p)).map(a => (
                    <button key={a.label} type="button" className={`btn btn-small ${a.tone ?? ''}`} data-testid={a.testid(p)} disabled={change.busy} onClick={() => void press(a, p)}>{a.label}</button>
                  ))}
                </div>
              ),
            },
          ]} />
      )}

      {invite && inviting && (
        <InviteModal title={`Invite ${one}`} roles={below} invite={invite} onInvited={() => setInvited(n => n + 1)} onClose={() => setInviting(false)} />
      )}
      {resetLink && (
        // Only Done closes it: a lost link is replaced by making another.
        <Modal title="Password reset link" testid="reset-modal" locked onClose={() => setResetLink(null)}>
          <OneTimeLinkPanel tid="reset" heading={`A new password for ${resetLink.email}`} page="reset-password" token={resetLink.token} made={resetLink.reset_url} onClose={() => setResetLink(null)}
            note={`No email is sent: give this link to ${resetLink.email} only, since whoever opens it sets the account’s password. It works once, until ${whenText(resetLink.expires_at)}, and is not shown again.`} />
        </Modal>
      )}
      {invite && activeOrg && <PendingInvitations orgId={activeOrg} version={invited} />}
    </div>
  );
}

/** Invite someone: who and as what, then the link to hand them. litegen sends no email, and shows the link this once. */
function InviteModal({ title, roles, invite, onInvited, onClose }: {
  title: string;
  roles: readonly string[];
  invite: (who: { email: string; role: Role }) => Promise<InviteResponse>;
  onInvited: () => void;
  onClose: () => void;
}) {
  const [email, setEmail] = useState('');
  const [role, setRole] = useState(roles.includes('member') ? 'member' : roles[0]);
  const [made, setMade] = useState<InviteResponse | null>(null);
  const send = useAction();

  const submit = (e: FormEvent) => {
    e.preventDefault();
    void send.run(async () => {
      setMade(await invite({ email: email.trim(), role: role as Role }));
      onInvited();
    });
  };

  return (
    <Modal title={title} testid="invite-modal" locked={made !== null} onClose={onClose}>
      {made ? (
        <OneTimeLinkPanel tid="invite" heading={`Invitation created for ${made.email}`} page="invite" token={made.token} made={made.invite_url} onClose={onClose}
          note={`No email is sent: copy this link and give it to them. It opens until ${whenText(made.expires_at)}, once, and is not shown again.`} />
      ) : (
        <form className="form-stack" onSubmit={submit}>
          <Field label="Email">
            <input className="input" data-testid="invite-email" type="email" data-autofocus placeholder="user@example.com" required value={email} onChange={e => setEmail(e.target.value)} />
          </Field>
          <Field label="Role" note={<span data-testid="invite-role-may">{MAY[role as Role]}</span>}>
            <select className="input" data-testid="invite-role" value={role} onChange={e => setRole(e.target.value)}>
              {roles.map(r => <option key={r} value={r}>{named(r)}</option>)}
            </select>
          </Field>
          <ErrorBanner error={send.error} testid="invite-send-error" />
          <div className="row-actions">
            <button type="submit" className="btn btn-primary" data-testid="invite-send" disabled={send.busy}>{send.busy ? 'Creating…' : 'Create invitation link'}</button>
            <button type="button" className="btn" onClick={onClose}>Cancel</button>
          </div>
        </form>
      )}
    </Modal>
  );
}
