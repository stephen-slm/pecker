import type * as React from "react"
import { cn } from "@/lib/utils"

function Alert({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div role="alert" className={cn("grid grid-cols-[auto_1fr] gap-x-2 rounded-md border border-warning/50 bg-warning-muted p-3 text-warning-foreground", className)} {...props} /> }
function AlertTitle({ className, ...props }: React.HTMLAttributes<HTMLHeadingElement>) { return <h3 className={cn("col-start-2 text-xs font-semibold", className)} {...props} /> }
function AlertDescription({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div className={cn("col-start-2 text-xs text-pretty", className)} {...props} /> }
export { Alert, AlertTitle, AlertDescription }
