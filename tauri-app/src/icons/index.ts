import {
  Rows as PhRows,
  FileArrowUp as PhFileArrowUp,
  StackPlus as PhStackPlus,
  AlignBottom as PhAlignBottom,
  AlignBottomSimple as PhAlignBottomSimple,
  AlignCenterHorizontalSimple as PhAlignCenterHorizontalSimple,
  AlignCenterVertical as PhAlignCenterVertical,
  AlignCenterVerticalSimple as PhAlignCenterVerticalSimple,
  AlignLeftSimple as PhAlignLeftSimple,
  AlignRightSimple as PhAlignRightSimple,
  AlignTop as PhAlignTop,
  AlignTopSimple as PhAlignTopSimple,
  Angle as PhAngle,
  ArrowClockwise as PhArrowClockwise,
  ArrowCounterClockwise as PhArrowCounterClockwise,
  ArrowDown as PhArrowDown,
  ArrowDownLeft as PhArrowDownLeft,
  ArrowDownRight as PhArrowDownRight,
  ArrowLeft as PhArrowLeft,
  ArrowRight as PhArrowRight,
  ArrowSquareIn as PhArrowSquareIn,
  ArrowUUpLeft as PhArrowUUpLeft,
  ArrowUUpRight as PhArrowUUpRight,
  ArrowUp as PhArrowUp,
  ArrowUpLeft as PhArrowUpLeft,
  ArrowUpRight as PhArrowUpRight,
  ArrowsClockwise as PhArrowsClockwise,
  ArrowsLeftRight as PhArrowsLeftRight,
  ArrowsOutCardinal as PhArrowsOutCardinal,
  ArrowsOutLineHorizontal as PhArrowsOutLineHorizontal,
  ArrowsOutLineVertical as PhArrowsOutLineVertical,
  ArrowsOutSimple as PhArrowsOutSimple,
  Barcode as PhBarcode,
  Broadcast as PhBroadcast,
  Camera as PhCamera,
  CaretDown as PhCaretDown,
  CaretLeft as PhCaretLeft,
  CaretLineLeft as PhCaretLineLeft,
  CaretLineRight as PhCaretLineRight,
  CaretRight as PhCaretRight,
  CaretUp as PhCaretUp,
  Check as PhCheck,
  CheckCircle as PhCheckCircle,
  CheckSquare as PhCheckSquare,
  Circle as PhCircle,
  Clipboard as PhClipboard,
  ClipboardText as PhClipboardText,
  Clock as PhClock,
  ClockCounterClockwise as PhClockCounterClockwise,
  Copy as PhCopy,
  Cpu as PhCpu,
  Crop as PhCrop,
  Crosshair as PhCrosshair,
  CrosshairSimple as PhCrosshairSimple,
  Cube as PhCube,
  Cursor as PhCursor,
  DotsSixVertical as PhDotsSixVertical,
  DownloadSimple as PhDownloadSimple,
  Eye as PhEye,
  EyeSlash as PhEyeSlash,
  FileArrowDown as PhFileArrowDown,
  FileCode as PhFileCode,
  FileImage as PhFileImage,
  FilePlus as PhFilePlus,
  FileText as PhFileText,
  Flame as PhFlame,
  FlipHorizontal as PhFlipHorizontal,
  FlipVertical as PhFlipVertical,
  FloppyDisk as PhFloppyDisk,
  FloppyDiskBack as PhFloppyDiskBack,
  FolderOpen as PhFolderOpen,
  FrameCorners as PhFrameCorners,
  Gauge as PhGauge,
  Gear as PhGear,
  GearSix as PhGearSix,
  GridNine as PhGridNine,
  HardDrive as PhHardDrive,
  Hexagon as PhHexagon,
  House as PhHouse,
  Image as PhImage,
  Info as PhInfo,
  Keyboard as PhKeyboard,
  Lightning as PhLightning,
  LightningSlash as PhLightningSlash,
  LinkBreak as PhLinkBreak,
  LinkSimple as PhLinkSimple,
  Lock as PhLock,
  LockOpen as PhLockOpen,
  Magnet as PhMagnet,
  MagnifyingGlass as PhMagnifyingGlass,
  MagnifyingGlassMinus as PhMagnifyingGlassMinus,
  MagnifyingGlassPlus as PhMagnifyingGlassPlus,
  MapPin as PhMapPin,
  Minus as PhMinus,
  Monitor as PhMonitor,
  NavigationArrow as PhNavigationArrow,
  Octagon as PhOctagon,
  PaperPlaneTilt as PhPaperPlaneTilt,
  Path as PhPath,
  Pause as PhPause,
  Command as PhCommand,
  Pen as PhPen,
  PencilSimple as PhPencilSimple,
  PenNib as PhPenNib,
  Pentagon as PhPentagon,
  Play as PhPlay,
  Plugs as PhPlugs,
  Plus as PhPlus,
  Printer as PhPrinter,
  QrCode as PhQrCode,
  RadioButton as PhRadioButton,
  Ruler as PhRuler,
  Scan as PhScan,
  Scissors as PhScissors,
  SelectionAll as PhSelectionAll,
  SelectionSlash as PhSelectionSlash,
  Shapes as PhShapes,
  ShieldCheck as PhShieldCheck,
  SkipBack as PhSkipBack,
  SkipForward as PhSkipForward,
  SlidersHorizontal as PhSlidersHorizontal,
  Sparkle as PhSparkle,
  SpinnerGap as PhSpinnerGap,
  SplitHorizontal as PhSplitHorizontal,
  Square as PhSquare,
  SquaresFour as PhSquaresFour,
  Stack as PhStack,
  Star as PhStar,
  Swatches as PhSwatches,
  Target as PhTarget,
  TerminalWindow as PhTerminalWindow,
  TextAlignCenter as PhTextAlignCenter,
  TextAlignLeft as PhTextAlignLeft,
  TextAlignRight as PhTextAlignRight,
  TextT as PhTextT,
  TextB as PhTextB,
  TextItalic as PhTextItalic,
  Trash as PhTrash,
  WebcamSlash as PhWebcamSlash,
  TreeStructure as PhTreeStructure,
  Triangle as PhTriangle,
  Unite as PhUnite,
  UploadSimple as PhUploadSimple,
  User as PhUser,
  Warning as PhWarning,
  Wind as PhWind,
  Wrench as PhWrench,
  X as PhX,
  XCircle as PhXCircle,
  BezierCurve as PhBezierCurve,
  CirclesThree as PhCirclesThree,
  CopySimple as PhCopySimple,
  DotsNine as PhDotsNine,
  Flag as PhFlag,
  LineSegments as PhLineSegments,
  VideoCamera as PhVideoCamera,
  WaveSine as PhWaveSine,
} from '@phosphor-icons/react';
import { makeIcon } from './makeIcon';

// One component per icon the app uses, under the name call sites already import.
export const AlignCenter = makeIcon(PhTextAlignCenter);
export const AlignCenterHorizontal = makeIcon(PhAlignCenterVerticalSimple);
export const AlignCenterVertical = makeIcon(PhAlignCenterHorizontalSimple);
export const AlignEndHorizontal = makeIcon(PhAlignBottomSimple);
export const AlignEndVertical = makeIcon(PhAlignRightSimple);
export const AlignHorizontalSpaceAround = makeIcon(PhArrowsOutLineHorizontal);
export const AlignLeft = makeIcon(PhTextAlignLeft);
export const AlignRight = makeIcon(PhTextAlignRight);
export const AlignStartHorizontal = makeIcon(PhAlignTopSimple);
export const AlignStartVertical = makeIcon(PhAlignLeftSimple);
export const AlignVerticalJustifyCenter = makeIcon(PhAlignCenterVertical);
export const AlignVerticalJustifyEnd = makeIcon(PhAlignBottom);
export const AlignVerticalJustifyStart = makeIcon(PhAlignTop);
export const AlignVerticalSpaceAround = makeIcon(PhArrowsOutLineVertical);
export const ArrowDown = makeIcon(PhArrowDown);
export const ArrowDownLeft = makeIcon(PhArrowDownLeft);
export const ArrowDownRight = makeIcon(PhArrowDownRight);
export const ArrowLeft = makeIcon(PhArrowLeft);
export const ArrowLeftRight = makeIcon(PhArrowsLeftRight);
export const ArrowRight = makeIcon(PhArrowRight);
export const ArrowUp = makeIcon(PhArrowUp);
export const ArrowUpLeft = makeIcon(PhArrowUpLeft);
export const ArrowUpRight = makeIcon(PhArrowUpRight);
export const Barcode = makeIcon(PhBarcode);
export const Boxes = makeIcon(PhCube);
export const Cable = makeIcon(PhPlugs);
export const Camera = makeIcon(PhCamera);
export const CameraOff = makeIcon(PhWebcamSlash);
export const Check = makeIcon(PhCheck);
export const CheckSquare = makeIcon(PhCheckSquare);
export const ChevronDown = makeIcon(PhCaretDown);
export const ChevronLeft = makeIcon(PhCaretLeft);
export const ChevronRight = makeIcon(PhCaretRight);
export const ChevronUp = makeIcon(PhCaretUp);
export const Circle = makeIcon(PhCircle);
export const CircleCheck = makeIcon(PhCheckCircle);
export const CircleDot = makeIcon(PhRadioButton);
export const CircleX = makeIcon(PhXCircle);
export const ClipboardCopy = makeIcon(PhClipboardText);
export const ClipboardPaste = makeIcon(PhClipboard);
export const Clock3 = makeIcon(PhClock);
export const Combine = makeIcon(PhUnite);
export const Command = makeIcon(PhCommand);
export const Copy = makeIcon(PhCopy);
export const CopyPlus = makeIcon(PhStackPlus);
export const Cpu = makeIcon(PhCpu);
export const Crop = makeIcon(PhCrop);
export const Crosshair = makeIcon(PhCrosshair);
export const Download = makeIcon(PhDownloadSimple);
export const Eye = makeIcon(PhEye);
export const EyeOff = makeIcon(PhEyeSlash);
export const FileCode = makeIcon(PhFileCode);
export const FileDown = makeIcon(PhFileArrowDown);
export const FileInput = makeIcon(PhFileArrowUp);
export const FilePlus = makeIcon(PhFilePlus);
export const FileText = makeIcon(PhFileText);
export const Flame = makeIcon(PhFlame);
export const FlipHorizontal2 = makeIcon(PhFlipHorizontal);
export const FlipVertical2 = makeIcon(PhFlipVertical);
export const Focus = makeIcon(PhTarget);
export const FolderOpen = makeIcon(PhFolderOpen);
export const Frame = makeIcon(PhFrameCorners);
export const Gauge = makeIcon(PhGauge);
export const Grid3x3 = makeIcon(PhGridNine);
export const GripVertical = makeIcon(PhDotsSixVertical);
export const Group = makeIcon(PhSelectionAll);
export const HardDrive = makeIcon(PhHardDrive);
export const Hexagon = makeIcon(PhHexagon);
export const History = makeIcon(PhClockCounterClockwise);
export const Home = makeIcon(PhHouse);
export const Image = makeIcon(PhImage);
export const ImageDown = makeIcon(PhFileImage);
export const ImageIcon = makeIcon(PhImage);
export const Info = makeIcon(PhInfo);
export const Import = makeIcon(PhArrowSquareIn);
export const Keyboard = makeIcon(PhKeyboard);
export const Layers3 = makeIcon(PhStack);
export const LayoutGrid = makeIcon(PhSquaresFour);
export const Link2 = makeIcon(PhLinkSimple);
export const ListTree = makeIcon(PhTreeStructure);
export const LoaderCircle = makeIcon(PhSpinnerGap);
export const LocateFixed = makeIcon(PhCrosshairSimple);
export const Lock = makeIcon(PhLock);
export const Magnet = makeIcon(PhMagnet);
export const MapPin = makeIcon(PhMapPin);
export const Maximize2 = makeIcon(PhArrowsOutSimple);
export const Minus = makeIcon(PhMinus);
export const Monitor = makeIcon(PhMonitor);
export const MousePointer2 = makeIcon(PhCursor);
export const Move = makeIcon(PhArrowsOutCardinal);
export const Navigation = makeIcon(PhNavigationArrow);
export const Octagon = makeIcon(PhOctagon);
export const Pause = makeIcon(PhPause);
export const PenLine = makeIcon(PhPen);
export const Pencil = makeIcon(PhPencilSimple);
export const PenTool = makeIcon(PhPenNib);
export const Pentagon = makeIcon(PhPentagon);
export const Play = makeIcon(PhPlay);
export const Plus = makeIcon(PhPlus);
export const Printer = makeIcon(PhPrinter);
export const QrCode = makeIcon(PhQrCode);
export const Radar = makeIcon(PhBroadcast);
export const Redo2 = makeIcon(PhArrowUUpRight);
export const RefreshCw = makeIcon(PhArrowsClockwise);
export const RotateCcw = makeIcon(PhArrowCounterClockwise);
export const RotateCw = makeIcon(PhArrowClockwise);
export const Route = makeIcon(PhPath);
export const Ruler = makeIcon(PhRuler);
export const Save = makeIcon(PhFloppyDisk);
export const SaveAll = makeIcon(PhFloppyDiskBack);
export const Scan = makeIcon(PhScan);
export const ScanLine = makeIcon(PhRows);
export const ScissorsLineDashed = makeIcon(PhScissors);
export const Search = makeIcon(PhMagnifyingGlass);
export const Send = makeIcon(PhPaperPlaneTilt);
export const Settings = makeIcon(PhGear);
export const Settings2 = makeIcon(PhGearSix);
export const Shapes = makeIcon(PhShapes);
export const ShieldCheck = makeIcon(PhShieldCheck);
export const SkipBack = makeIcon(PhSkipBack);
export const SkipForward = makeIcon(PhSkipForward);
export const SlidersHorizontal = makeIcon(PhSlidersHorizontal);
export const Sparkles = makeIcon(PhSparkle);
export const Split = makeIcon(PhSplitHorizontal);
export const Square = makeIcon(PhSquare);
export const Star = makeIcon(PhStar);
export const Swatches = makeIcon(PhSwatches);
export const StepBack = makeIcon(PhCaretLineLeft);
export const StepForward = makeIcon(PhCaretLineRight);
export const Terminal = makeIcon(PhTerminalWindow);
export const Trash2 = makeIcon(PhTrash);
export const Triangle = makeIcon(PhTriangle);
export const TriangleAlert = makeIcon(PhWarning);
export const TriangleRight = makeIcon(PhAngle);
export const Type = makeIcon(PhTextT);
export const Bold = makeIcon(PhTextB);
export const Italic = makeIcon(PhTextItalic);
export const Undo2 = makeIcon(PhArrowUUpLeft);
export const Ungroup = makeIcon(PhSelectionSlash);
export const Unlink2 = makeIcon(PhLinkBreak);
export const Unlock = makeIcon(PhLockOpen);
export const Upload = makeIcon(PhUploadSimple);
export const UserRound = makeIcon(PhUser);
export const VideoCamera = makeIcon(PhVideoCamera);
export const Wind = makeIcon(PhWind);
export const Wrench = makeIcon(PhWrench);
export const X = makeIcon(PhX);
export const Zap = makeIcon(PhLightning);
export const ZapOff = makeIcon(PhLightningSlash);
export const ZoomIn = makeIcon(PhMagnifyingGlassPlus);
export const ZoomOut = makeIcon(PhMagnifyingGlassMinus);
// Design tool rail glyphs (stage 3 mockup rail).
export const BezierCurve = makeIcon(PhBezierCurve);
export const CirclesThree = makeIcon(PhCirclesThree);
export const CopySimple = makeIcon(PhCopySimple);
export const DotsNine = makeIcon(PhDotsNine);
export const Flag = makeIcon(PhFlag);
export const LineSegments = makeIcon(PhLineSegments);
export const WaveSine = makeIcon(PhWaveSine);
export { AlignCamera, DualStar, FitToBed, FrameTrace, MachineHome, Slash } from './custom';
