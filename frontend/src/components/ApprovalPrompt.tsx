import { useEffect, useState } from "react";
import { useApprovalPrompt, waitForApproval, type Approval, type ApprovalStatus } from "../lib/approval";
import { Icon } from "./icons";
import { Modal } from "./ui";

/** The waiting card for "Approve on your phone": a big number and a live status. */
export function PhoneApprovalCard({ approval, status }: { approval: Approval; status: ApprovalStatus | "waiting" }) {
  return (
    <div className="flex flex-col items-center gap-4 py-2 text-center">
      <span className="flex size-14 items-center justify-center rounded-[20px] bg-ink text-white">
        <Icon name="phone" size={26} />
      </span>
      <p className="text-[15px] leading-relaxed text-body">
        Open <span className="font-semibold text-ink">Feather</span> on your phone, tap <span className="font-semibold text-ink">Approve</span> and pick this number:
      </p>
      <span className="font-display text-[64px] leading-none font-extrabold tracking-tight text-ink" aria-label={`Number ${approval.code}`}>
        {approval.code}
      </span>
      <p className="text-[13px] text-muted">{approval.summary}</p>
      <p className={`text-[13px] font-medium ${status === "denied" || status === "expired" ? "text-rose" : "text-muted"}`} role="status">
        {status === "waiting" || status === "pending"
          ? "Waiting for your phone…"
          : status === "approved"
            ? "Approved"
            : status === "denied"
              ? "Denied on your phone."
              : "Timed out. Try again."}
      </p>
    </div>
  );
}

/** Mounted once at the app root; shows up when an admin action needs the phone. */
export function ApprovalPrompt() {
  const current = useApprovalPrompt((s) => s.current);
  const close = useApprovalPrompt((s) => s.close);
  const [status, setStatus] = useState<ApprovalStatus | "waiting">("waiting");

  useEffect(() => {
    if (!current) return;
    setStatus("waiting");
    const ctl = new AbortController();
    void waitForApproval(current, ctl.signal).then((s) => {
      if (ctl.signal.aborted) return;
      setStatus(s);
      if (s === "approved") close(true);
    });
    return () => ctl.abort();
  }, [current, close]);

  return (
    <Modal
      open={current !== null}
      onClose={() => close(false)}
      width={420}
      title="Approve on your phone"
      footer={
        <button type="button" className="btn btn-secondary btn-sm" onClick={() => close(false)}>
          Cancel
        </button>
      }
    >
      {current && <PhoneApprovalCard approval={current} status={status} />}
    </Modal>
  );
}
