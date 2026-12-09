import { createBrowserRouter, Outlet } from "react-router";
import { RequireAuth } from "@/components/RequireAuth";
import { AcceptInvitationPage, ForgotPasswordPage, LoginPage, RegisterPage, ResetPasswordPage, VerifyEmailPage } from "@/pages/auth";
import { DashboardPage } from "@/pages/dashboard";
import { AgentEditorPage, AgentsPage } from "@/pages/agents";
import { NumbersPage } from "@/pages/numbers";
import { CallDetailPage, CallsPage } from "@/pages/calls";
import { TicketDetailPage, TicketsPage } from "@/pages/tickets";
import { ContactsPage, CustomersPage, DevicesPage } from "@/pages/directory";
import { ArticleEditorPage, KnowledgePage } from "@/pages/knowledge";
import { IntegrationsPage } from "@/pages/integrations";
import { HoursPage } from "@/pages/hours";
import { EscalationPage } from "@/pages/escalation";
import { AuditPage, UsagePage } from "@/pages/reports";
import { SettingsPage } from "@/pages/settings";

export const router = createBrowserRouter([
  { path: "/login", element: <LoginPage /> },
  { path: "/register", element: <RegisterPage /> },
  { path: "/forgot-password", element: <ForgotPasswordPage /> },
  { path: "/reset-password", element: <ResetPasswordPage /> },
  { path: "/verify-email", element: <VerifyEmailPage /> },
  { path: "/accept-invitation", element: <AcceptInvitationPage /> },
  {
    element: <RequireAuth />,
    children: [
      { path: "/", element: <DashboardPage /> },
      { path: "/agents", element: <AgentsPage /> },
      { path: "/agents/:id", element: <AgentEditorPage /> },
      { path: "/numbers", element: <NumbersPage /> },
      { path: "/calls", element: <CallsPage /> },
      { path: "/calls/:id", element: <CallDetailPage /> },
      { path: "/tickets", element: <TicketsPage /> },
      { path: "/tickets/:id", element: <TicketDetailPage /> },
      { path: "/customers", element: <CustomersPage /> },
      { path: "/contacts", element: <ContactsPage /> },
      { path: "/devices", element: <DevicesPage /> },
      { path: "/knowledge", element: <KnowledgePage /> },
      { path: "/knowledge/articles/:id", element: <ArticleEditorPage /> },
      { path: "/integrations", element: <IntegrationsPage /> },
      { path: "/hours", element: <HoursPage /> },
      { path: "/escalation", element: <EscalationPage /> },
      { path: "/usage", element: <UsagePage /> },
      { path: "/audit", element: <AuditPage /> },
      { path: "/settings", element: <SettingsPage /> },
    ],
  },
  { path: "*", element: <Outlet /> },
]);
