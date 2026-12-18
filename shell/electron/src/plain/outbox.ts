// SPDX-License-Identifier: GPL-3.0-or-later

/** Messages of a page that may be on their way to main at once; the rest wait in the page's own process. */
export const UNDER_WAY = 16;
/** A queue that has handed over this many drops them from its front, so that a long one is not shifted for each. */
const COMPACT_AFTER = 1024;

interface Waiting {
  readonly message: string;
  readonly withdrawn: (() => boolean) | undefined;
  readonly taken: () => void;
  readonly failed: (error: unknown) => void;
}

/**
 * The brake between a page and main, used by the preload script. A message goes when fewer than UNDER_WAY are on their
 * way, and it is on its way until main has taken it. Without it a page that sends without a pause fills main's queue,
 * and every other window waits behind it; shell A's page has one batch under way for the same reason.
 */
export class Outbox {
  readonly #deliver: (message: string) => Promise<unknown>;
  #waiting: Waiting[] = [];
  #next = 0;
  #underWay = 0;
  #pumping = false;

  /** `deliver` resolves when main has taken the message; the messages are delivered in the order of the calls. */
  constructor(deliver: (message: string) => Promise<unknown>) {
    this.#deliver = deliver;
  }

  /** The messages that the queue holds, with those it has handed over and not yet dropped from its front. */
  get size(): number {
    return this.#waiting.length;
  }

  /**
   * Resolves when main has taken the message. `withdrawn` is asked when its turn comes; a message that it calls
   * withdrawn is not sent, and the call rejects.
   */
  send(message: string, withdrawn?: () => boolean): Promise<void> {
    return new Promise((taken, failed) => {
      this.#waiting.push({ message, withdrawn, taken, failed });
      this.#pump();
    });
  }

  #pump(): void {
    // `withdrawn` is the page's code and may send again. Such a call only queues its message, and the loop that runs
    // takes it in its turn; a second loop would find the same free place and pass the brake and the messages before it.
    if (this.#pumping) return;
    this.#pumping = true;
    try {
      this.#handOver();
    } finally {
      this.#pumping = false;
    }
  }

  #handOver(): void {
    while (this.#underWay < UNDER_WAY && this.#next < this.#waiting.length) {
      const { message, withdrawn, taken, failed } = this.#waiting[this.#next++] as Waiting;
      if (isWithdrawn(withdrawn)) {
        failed(new Error("the message was withdrawn before it was sent"));
        continue;
      }
      this.#underWay++;
      const done = () => {
        this.#underWay--;
        this.#pump();
      };
      this.#deliver(message).then(
        () => {
          taken();
          done();
        },
        (error: unknown) => {
          failed(error);
          done();
        },
      );
    }
    if (this.#next === this.#waiting.length) {
      this.#waiting = [];
      this.#next = 0;
    } else if (this.#next >= COMPACT_AFTER && this.#next * 2 >= this.#waiting.length) {
      this.#waiting = this.#waiting.slice(this.#next);
      this.#next = 0;
    }
  }
}

/** A page that is gone can no longer answer; its message is not sent either. */
function isWithdrawn(withdrawn: (() => boolean) | undefined): boolean {
  try {
    return withdrawn?.() === true;
  } catch {
    return true;
  }
}
