import { Nucleo64Board, type Nucleo64BoardProps } from "./Nucleo64Board";

export function NucleoF411reBoard(props: Nucleo64BoardProps) {
  return <Nucleo64Board {...props} board="nucleo-f411re" />;
}
