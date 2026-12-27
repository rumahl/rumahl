import { expect, test } from "vitest";
import type { DiskDevice } from "../system-info";
import { groupStorageDevices } from "./system-settings-parts";

function device(name: string, kind: string, parent?: string | null): DiskDevice {
  return {
    name, kind, size: 1024, mount: null, fstype: null, model: null, percent: null, level: "information",
    ...(parent === undefined ? {} : { parent })
  };
}

test("groups partitions by reported topology and supports older storage responses", () => {
  const sata = device("sda", "disk");
  const nvme = device("nvme0n1", "disk");
  const mapped = device("partition-a", "part", "sda");
  const legacySata = device("sda2", "part");
  const legacyNvme = device("nvme0n1p2", "part");
  const missingParent = device("sda3", "part", null);
  const virtual = device("dm-0", "crypt", "sda");
  const orphan = device("sdb1", "part");
  expect(groupStorageDevices([mapped, nvme, virtual, sata, legacySata, legacyNvme, missingParent, orphan])).toEqual({
    drives: [
      { device: nvme, partitions: [legacyNvme] },
      { device: sata, partitions: [mapped, legacySata] }
    ],
    other: [virtual, missingParent, orphan]
  });
});
