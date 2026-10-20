import { Fragment } from "react";
import { Link } from "react-router";
import { useInstances } from "../../api/queries";

/** The instances whose assignments use a target, each linked to where they choose it. */
export function UsedBy({ ids }: { ids: number[] }) {
  const instances = useInstances();
  return ids.map((id, i) => (
    <Fragment key={id}>
      {i > 0 && ", "}
      <Link to={`/instances/${id}?tab=assignments`}>
        {instances.data?.find((x) => x.id === id)?.name ?? `instance #${id}`}
      </Link>
    </Fragment>
  ));
}
