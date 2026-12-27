import { createContext, useContext, type ReactNode } from 'react';

export interface Question {
  /** What is about to happen, naming its target: "Remove ana@acme.com?" */
  title: string;
  /** What is lost, and for whom. */
  body: ReactNode;
  /** The button that does it: "Remove". */
  action: string;
  /** A name to type first: for deleting an organization, or handing one over. */
  typed?: string;
}

/** Resolves to true once the person has agreed. */
export type Ask = (question: Question) => Promise<boolean>;

export const ConfirmContext = createContext<Ask | null>(null);

/** Ask before anything that can't be undone. */
export function useConfirm(): Ask {
  const ask = useContext(ConfirmContext);
  if (!ask) throw new Error('useConfirm must be used within a ConfirmProvider');
  return ask;
}
