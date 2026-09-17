/**
 * Minimal typings for the CJS build we import. The package ships no types.
 *
 * Session role names follow zmodem.js: a "send" session means we send files
 * (the peer ran `rz`); a "receive" session means the peer is sending (`sz`).
 */
declare module "zmodem.js/src/zmodem_browser" {
  export interface ZmodemFileDetails {
    name: string;
    size?: number;
    mtime?: Date | number;
    mode?: number;
    files_remaining?: number;
    bytes_remaining?: number;
  }

  export interface ZmodemTransfer {
    get_details(): ZmodemFileDetails;
    get_offset(): number;
    send(bytes: Uint8Array | number[]): void;
    end(bytes?: Uint8Array | number[]): Promise<void>;
  }

  export interface ZmodemOffer {
    get_details(): ZmodemFileDetails;
    get_offset(): number;
    skip(): void;
    accept(opts?: { on_input?: (payload: Uint8Array | number[]) => void }): Promise<unknown>;
    on(event: "input" | "complete", handler: (payload?: Uint8Array | number[]) => void): ZmodemOffer;
  }

  export interface ZmodemSession {
    type: "send" | "receive";
    on(event: "offer", handler: (offer: ZmodemOffer) => void): ZmodemSession;
    on(event: "session_end" | "garbage", handler: (...args: unknown[]) => void): ZmodemSession;
    start(): Promise<unknown>;
    send_offer(params: ZmodemFileDetails): Promise<ZmodemTransfer | undefined>;
    close(): Promise<void>;
    abort(): void;
    aborted(): boolean;
  }

  export interface ZmodemDetection {
    confirm(): ZmodemSession;
    deny(): void;
    is_valid(): boolean;
    get_session_role(): "send" | "receive";
  }

  export interface ZmodemSentryOptions {
    to_terminal: (octets: number[]) => void;
    sender: (octets: number[]) => void;
    on_detect: (detection: ZmodemDetection) => void;
    on_retract: () => void;
  }

  export class Sentry {
    constructor(options: ZmodemSentryOptions);
    consume(input: Uint8Array | number[] | ArrayBuffer): void;
  }

  const Zmodem: {
    Sentry: typeof Sentry;
  };

  export default Zmodem;
}
