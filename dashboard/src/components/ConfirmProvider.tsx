import { useCallback, useId, useState, type ReactNode } from 'react';
import Modal from './Modal';
import { ConfirmContext, type Ask, type Question } from './confirm';

function ConfirmDialog({ question, onAnswer }: { question: Question; onAnswer: (yes: boolean) => void }) {
  const bodyId = useId();
  const [typed, setTyped] = useState('');
  const agreed = !question.typed || typed.trim() === question.typed.trim();
  return (
    <Modal alert title={question.title} testid="confirm-dialog" describedBy={bodyId} onClose={() => onAnswer(false)}>
      <form onSubmit={e => { e.preventDefault(); if (agreed) onAnswer(true); }}>
        <div id={bodyId} className="modal-text">{question.body}</div>
        {question.typed && (
          <label className="field">
            <span className="field-label">Type <strong>{question.typed.trim()}</strong> to confirm</span>
            <input className="input" data-testid="confirm-typed" data-autofocus autoComplete="off" value={typed} onChange={e => setTyped(e.target.value)} />
          </label>
        )}
        <div className="modal-actions">
          <button type="submit" className="btn btn-danger-solid" data-testid="confirm-ok" disabled={!agreed}>{question.action}</button>
          {/* The safe answer is the one the keyboard starts on. */}
          <button type="button" className="btn btn-secondary" data-testid="confirm-cancel" data-autofocus={question.typed ? undefined : true}
            onClick={() => onAnswer(false)}>
            Cancel
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** Draws the one dialog `useConfirm` asks with. */
export default function ConfirmProvider({ children }: { children: ReactNode }) {
  const [asked, setAsked] = useState<{ question: Question; resolve: (yes: boolean) => void } | null>(null);
  const ask = useCallback<Ask>(question => new Promise(resolve => {
    setAsked(before => {
      before?.resolve(false);
      return { question, resolve };
    });
  }), []);
  return (
    <ConfirmContext.Provider value={ask}>
      {children}
      {asked && (
        <ConfirmDialog question={asked.question} onAnswer={yes => { setAsked(null); asked.resolve(yes); }} />
      )}
    </ConfirmContext.Provider>
  );
}
