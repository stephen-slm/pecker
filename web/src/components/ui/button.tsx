import * as React from "react"
import { Slot } from "@radix-ui/react-slot"
import { cva, type VariantProps } from "class-variance-authority"
import { cn } from "@/lib/utils"

const buttonVariants = cva("inline-flex h-8 touch-manipulation items-center justify-center gap-2 whitespace-nowrap rounded-md px-3 text-xs font-semibold outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:ring-offset-background disabled:pointer-events-none disabled:opacity-50", {
  variants: {
    variant: {
      default: "border border-primary bg-primary text-primary-foreground hover:bg-primary-hover",
      secondary: "border border-border bg-secondary text-secondary-foreground hover:border-border-strong hover:bg-secondary-hover active:bg-secondary-active",
      ghost: "border border-transparent bg-transparent text-foreground hover:border-border hover:bg-secondary-hover active:bg-secondary-active",
      destructive: "border border-destructive bg-destructive text-destructive-foreground hover:bg-destructive/90",
      outline: "border border-border bg-background text-foreground hover:border-border-strong hover:bg-secondary-hover active:bg-secondary-active",
    },
    size: { default: "h-8 px-3", sm: "h-7 px-2", icon: "size-8 p-0" },
  },
  defaultVariants: { variant: "default", size: "default" },
})

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement>, VariantProps<typeof buttonVariants> { asChild?: boolean }

function Button({ className, variant, size, asChild = false, ...props }: ButtonProps) {
  const Comp = asChild ? Slot : "button"
  return <Comp className={cn(buttonVariants({ variant, size }), className)} {...props} />
}

export { Button, buttonVariants }
