import type { Role } from './permissions';

/** What each role may do, in the words of the table in docs/accounts.md. */
export const MAY: Record<Role, string> = {
  owner: 'Everything, handing the organization over included. There is one.',
  admin: 'Everything but deleting the organization, handing it over, inviting Admins, and changing, removing, deactivating or resetting the Owner and other Admins.',
  member: 'Generate, and see their own requests and results. Make and manage API keys of their own, but not loosen what somebody else set of one.',
  viewer: 'Read: their own keys and requests, and the organization’s settings. Not generate, not ask for a price, not change anything.',
};
