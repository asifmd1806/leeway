import { cva, type VariantProps } from "class-variance-authority";
import { forwardRef, type ButtonHTMLAttributes } from "react";
import { cn } from "@/lib/cn";

// The window's buttons: outlined by default, solid in the accent color for the one main action, quiet
// for toolbars, and a danger look that only turns solid on hover, as in the old window.
export const buttonVariants = cva(
  "inline-flex items-center justify-center gap-[7px] whitespace-nowrap rounded-sm border font-medium transition-colors duration-100 disabled:opacity-40 [&_svg]:size-4 [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        outline: "border-border-strong bg-bg hover:enabled:bg-surface",
        primary:
          "border-accent bg-accent text-accent-text hover:enabled:opacity-85 disabled:border-border-strong disabled:bg-surface-2 disabled:text-text-3 disabled:opacity-100",
        ghost: "border-transparent bg-transparent text-text-2 hover:enabled:bg-surface-2 hover:enabled:text-text",
        danger:
          "border-text-3 bg-bg text-text hover:enabled:border-invert hover:enabled:bg-invert hover:enabled:text-invert-text",
        link: "border-0 bg-transparent p-0 font-normal text-text-2 underline underline-offset-[3px] hover:enabled:text-text",
      },
      size: {
        md: "px-[13px] py-[7px]",
        sm: "px-2.5 py-1 text-[12.5px]",
        icon: "p-[7px]",
        round: "size-8 rounded-full p-0",
        rail: "size-9 p-0 [&_svg]:size-[18px]",
        act: "p-1 [&_svg]:size-[13px]",
      },
    },
    compoundVariants: [{ variant: "link", className: "p-0" }],
    defaultVariants: { variant: "outline", size: "md" },
  },
);

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & VariantProps<typeof buttonVariants>;

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { className, variant, size, type, ...props },
  ref,
) {
  return (
    <button ref={ref} type={type || "button"} className={cn(buttonVariants({ variant, size }), className)} {...props} />
  );
});
