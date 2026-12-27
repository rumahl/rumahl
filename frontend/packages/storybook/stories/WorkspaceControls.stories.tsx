import { useState } from "react";
import type { Meta, StoryObj } from "@storybook/react-vite";
import { Button, EmptyState, PageIndicator, RumahlSearchField, RumahlSwitch } from "@rumahl/ui/components";
import { SearchIcon } from "@rumahl/ui/icons";

const meta = { title: "Components/Workspace Controls" } satisfies Meta;
export default meta;
type Story = StoryObj<typeof meta>;

function SearchExample() {
  const [query, setQuery] = useState("Calendar");
  return <RumahlSearchField aria-label="Search apps" placeholder="Search apps…" clearLabel="Clear search"
    value={query} onValueChange={setQuery} />;
}

function PagesExample() {
  const [page, setPage] = useState(1);
  return <PageIndicator label="Launcher pages" pageLabel={index => `Page ${index + 1}`}
    pageCount={3} activePage={page} onPageChange={setPage} />;
}

export const Search: Story = { render: () => <SearchExample /> };
export const Pages: Story = { render: () => <PagesExample /> };
export const NoResults: Story = {
  render: () => <EmptyState title="No apps found" description="Try a different search." icon={<SearchIcon />}
    action={<Button>Show all apps</Button>} />
};
export const StandaloneSwitch: Story = {
  render: () => <div style={{ display: "flex", justifyContent: "space-between", gap: 16 }}>
    <label htmlFor="workspace-notifications">Notifications</label>
    <RumahlSwitch id="workspace-notifications" defaultChecked />
  </div>
};
