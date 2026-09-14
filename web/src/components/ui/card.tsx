import type * as React from "react"
import { cn } from "@/lib/utils"

function Card({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div className={cn("rounded-lg border border-border bg-card text-card-foreground", className)} {...props} /> }
function CardHeader({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div className={cn("flex flex-col gap-1 border-b border-border p-4", className)} {...props} /> }
function CardTitle({ className, ...props }: React.HTMLAttributes<HTMLHeadingElement>) { return <h2 className={cn("text-sm font-semibold", className)} {...props} /> }
function CardDescription({ className, ...props }: React.HTMLAttributes<HTMLParagraphElement>) { return <p className={cn("text-xs text-muted-foreground", className)} {...props} /> }
function CardContent({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div className={cn("p-4", className)} {...props} /> }
function CardFooter({ className, ...props }: React.HTMLAttributes<HTMLDivElement>) { return <div className={cn("flex items-center border-t border-border p-4", className)} {...props} /> }

export { Card, CardHeader, CardTitle, CardDescription, CardContent, CardFooter }
