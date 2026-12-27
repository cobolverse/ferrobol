      * ORGANIZATION IS LINE SEQUENTIAL and ASSIGN TO "name" (issue #6):
      * a record is a line, written without its trailing spaces, read up
      * to its line feed and padded; a longer line is cut.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. LINESEQ.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT LF ASSIGN TO "lineseq.txt"
               ORGANIZATION IS LINE SEQUENTIAL.
           SELECT WIDE ASSIGN TO "lineseq.txt"
               ORGANIZATION IS LINE SEQUENTIAL.
       DATA DIVISION.
       FILE SECTION.
       FD LF.
       01 LREC PIC X(8).
       FD WIDE.
       01 WREC PIC X(12).
       WORKING-STORAGE SECTION.
       01 EOF PIC 9 VALUE 0.
       PROCEDURE DIVISION.
           OPEN OUTPUT WIDE
           MOVE "ab" TO WREC WRITE WREC
           MOVE SPACES TO WREC WRITE WREC
           MOVE "123456789012" TO WREC WRITE WREC
           MOVE "  lead" TO WREC WRITE WREC
           CLOSE WIDE
           OPEN EXTEND LF
           MOVE "more" TO LREC WRITE LREC
           CLOSE LF
           OPEN INPUT LF
           PERFORM UNTIL EOF = 1
               READ LF AT END MOVE 1 TO EOF
                   NOT AT END DISPLAY "[" LREC "]"
               END-READ
           END-PERFORM
           CLOSE LF
           STOP RUN.
