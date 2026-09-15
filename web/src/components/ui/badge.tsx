import type * as React from "react"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "@/lib/utils"

const badgeVariants = cva("inline-flex min-h-5 max-w-full items-center gap-1 rounded-full border px-2 py-0.5 text-[11px] font-semibold", {
  variants: {
    variant: {
      default: "border-accent-emphasis/50 bg-accent text-accent-foreground",
      secondary: "border-border bg-secondary text-secondary-foreground",
      outline: "border-border bg-transparent text-muted-foreground",
      warning: "border-warning/50 bg-warning-muted text-warning-foreground",
      destructive: "border-destructive/50 bg-destructive-muted text-destructive",
    },
  },
  defaultVariants: { variant: "default" },
})

function Badge({ className, variant, ...props }: React.HTMLAttributes<HTMLDivElement> & VariantProps<typeof badgeVariants>) {
  return <div className={cn(badgeVariants({ variant }), className)} {...props} />
}

export { Badge, badgeVariants }
