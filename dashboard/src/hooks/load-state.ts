// What a page holds of the questions it asks (`useLoad`), kept free of React
// so its rules are unit-tested: an answer is shown only as the answer to its
// own question, and a failure keeps only what answered that same question.

/** The questions answered so far. `null` stands for none. */
export interface Answers<T> {
  /** The newest question that was answered, well or not. */
  asked: string | null;
  /** Why that one failed, or ''. */
  error: string;
  /** The newest good answer, and the question it answers. */
  data?: T;
  dataOf: string | null;
}

export const NO_ANSWERS: Answers<never> = { asked: null, error: '', dataOf: null };

export function answered<T>(question: string, data: T): Answers<T> {
  return { asked: question, error: '', data, dataOf: question };
}

/** A failed re-read leaves the answer there was; a new question that failed leaves none, since what is held answers another. */
export function failed<T>(held: Answers<T>, question: string, error: string): Answers<T> {
  return held.dataOf === question ? { ...held, asked: question, error } : { asked: question, error, dataOf: null };
}

/** What a page that asks `question` now shows. `null` asks nothing. */
export interface Shown<T> {
  /** The newest good answer; undefined until there is one. */
  data: T | undefined;
  /** Why the newest read of this question failed, or ''. The answer there was stays. */
  error: string;
  /** Nothing to show yet, and nothing failed. */
  loading: boolean;
  /** `data` answers the question before; this one's answer is still to come. */
  pending: boolean;
}

export function shown<T>(held: Answers<T>, question: string | null): Shown<T> {
  if (question === null) return { data: undefined, error: '', loading: false, pending: false };
  const error = held.asked === question ? held.error : '';
  return {
    data: held.data,
    error,
    loading: held.data === undefined && !error,
    pending: held.data !== undefined && held.dataOf !== question,
  };
}
