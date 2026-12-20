import { DropdownMenu } from "radix-ui";
import { Check, ChevronRight } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/cn";

// Pop-up menus (the session ⋯ menu, a project card's menu, the reply copy menu, the model picker), on Radix's
// DropdownMenu: arrow keys, typeahead and Escape come with it.

export const Menu = DropdownMenu.Root;
export const MenuTrigger = DropdownMenu.Trigger;

// `onCloseAutoFocus` runs as the menu closes; call preventDefault() on its event to keep the focus off the trigger,
// for an item that moves the focus somewhere else, such as a search box.
export function MenuContent({
  children,
  align = "end",
  className,
  onCloseAutoFocus,
}: {
  children: ReactNode;
  align?: "start" | "end" | "center";
  className?: string;
  onCloseAutoFocus?: (e: Event) => void;
}) {
  return (
    <DropdownMenu.Portal>
      <DropdownMenu.Content
        align={align}
        // An item that opened a dialog keeps the focus in it, instead of the menu taking it back to its button.
        onCloseAutoFocus={(e) => {
          onCloseAutoFocus?.(e);
          if (document.querySelector('[role="dialog"], [role="alertdialog"]')) e.preventDefault();
        }}
        sideOffset={4}
        collisionPadding={8}
        className={cn(
          "float z-40 flex min-w-[190px] max-h-[var(--radix-dropdown-menu-content-available-height)] flex-col overflow-y-auto rounded-md border border-border-strong bg-bg p-[5px] shadow-pop",
          className,
        )}
      >
        {children}
      </DropdownMenu.Content>
    </DropdownMenu.Portal>
  );
}

const itemClass =
  "flex cursor-pointer select-none items-center gap-2 rounded-sm px-2.5 py-[7px] font-[450] outline-none data-[disabled]:cursor-default data-[disabled]:opacity-40 data-[highlighted]:bg-surface-2 [&_svg]:size-4";

export function MenuItem({
  children,
  onSelect,
  danger,
  disabled,
}: {
  children: ReactNode;
  onSelect: () => void;
  danger?: boolean;
  disabled?: boolean;
}) {
  return (
    <DropdownMenu.Item
      disabled={disabled}
      onSelect={onSelect}
      className={cn(itemClass, danger && "data-[highlighted]:bg-invert data-[highlighted]:text-invert-text")}
    >
      {children}
    </DropdownMenu.Item>
  );
}

export function MenuCheck({
  children,
  checked,
  onSelect,
  disabled,
}: {
  children: ReactNode;
  checked: boolean;
  onSelect: () => void;
  disabled?: boolean;
}) {
  return (
    <DropdownMenu.CheckboxItem
      checked={checked}
      disabled={disabled}
      onSelect={onSelect}
      className={cn(itemClass, "pr-8", checked && "font-semibold")}
    >
      <span className="flex-1">{children}</span>
      <DropdownMenu.ItemIndicator className="absolute right-2.5">
        <Check />
      </DropdownMenu.ItemIndicator>
    </DropdownMenu.CheckboxItem>
  );
}

export const MenuSep = () => <DropdownMenu.Separator className="mx-0.5 my-1 h-px bg-border" />;

export const MenuHeading = ({ children, className }: { children: ReactNode; className?: string }) => (
  <DropdownMenu.Label
    className={cn("px-2.5 pb-[3px] pt-1.5 text-[11px] font-semibold uppercase tracking-[.04em] text-text-3", className)}
  >
    {children}
  </DropdownMenu.Label>
);

export const MenuGroup = DropdownMenu.Group;

// A menu item that opens a second menu beside it (a project's "Move to section").
export function MenuSub({
  label,
  icon,
  children,
  disabled,
}: {
  label: ReactNode;
  icon?: ReactNode;
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <DropdownMenu.Sub>
      <DropdownMenu.SubTrigger disabled={disabled} className={cn(itemClass, "data-[state=open]:bg-surface-2")}>
        {icon}
        <span className="flex-1">{label}</span>
        <ChevronRight className="text-text-3" />
      </DropdownMenu.SubTrigger>
      <DropdownMenu.Portal>
        <DropdownMenu.SubContent
          sideOffset={6}
          collisionPadding={8}
          className="float z-40 flex min-w-[170px] max-h-[var(--radix-dropdown-menu-content-available-height)] flex-col overflow-y-auto rounded-md border border-border-strong bg-bg p-[5px] shadow-pop"
        >
          {children}
        </DropdownMenu.SubContent>
      </DropdownMenu.Portal>
    </DropdownMenu.Sub>
  );
}
