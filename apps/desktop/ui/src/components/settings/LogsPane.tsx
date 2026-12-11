// Settings > Logs & telemetry: the app log's level and how long its files are kept, and where they are.
// Labels and controls only.
import { FolderOpen, Copy } from "lucide-react";
import { Button } from "@/components/ui/button";
import { FormSelect } from "@/components/ui/select";
import { copyText } from "@/lib/format";
import { CAN_OPEN_FOLDERS, invoke } from "@/lib/transport";
import { useApp } from "@/store/app";
import { toast } from "@/store/toast";
import type { Form } from "./form";
import { SegmentedField, Setting } from "./parts";

export function LogsPane() {
  const dir = useApp((s) => s.info?.logs_dir) ?? "";
  const open = async () => {
    try {
      await invoke("open_logs_folder");
    } catch (e) {
      toast(String(e));
    }
  };
  const copy = async () => {
    await copyText(dir);
    toast("Copied the folder's path.");
  };
  return (
    <div>
      <Setting label="Log level">
        <SegmentedField<Form["log_level"]>
          name="log_level"
          label="Log level"
          options={[
            { value: "error", label: "Errors" },
            { value: "warn", label: "Warnings" },
            { value: "info", label: "Info" },
            { value: "debug", label: "Debug" },
            { value: "trace", label: "Trace" },
          ]}
        />
      </Setting>
      <Setting label="Keep logs for" htmlFor="s-log-keep">
        <FormSelect<Form>
          id="s-log-keep"
          name="log_keep"
          className="w-[200px] max-w-full self-start"
          options={[
            { value: "3", label: "3 days" },
            { value: "7", label: "7 days" },
            { value: "14", label: "14 days" },
            { value: "30", label: "30 days" },
            { value: "90", label: "90 days" },
          ]}
        />
      </Setting>
      <Setting label="Log files">
        <div className="flex items-center gap-3">
          <code className="min-w-0 flex-1 truncate font-code text-[12.5px] text-text-2" title={dir}>
            {dir}
          </code>
          {CAN_OPEN_FOLDERS ? (
            <Button size="sm" onClick={() => void open()}>
              <FolderOpen />
              Open folder
            </Button>
          ) : (
            <Button size="sm" onClick={() => void copy()}>
              <Copy />
              Copy path
            </Button>
          )}
        </div>
      </Setting>
    </div>
  );
}
